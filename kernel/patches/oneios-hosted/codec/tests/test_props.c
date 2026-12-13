// SPDX-License-Identifier: BSD-2-Clause-Patent
//
// The host test of OneiOSCodecProps.h, the code the staged DroidVMVTHost.cpp (edit 13) runs in the kernel
// (kernel/tests/host.sh builds and runs it):
//   table     the properties esup lists: AVAssetWriter's usual output settings are all there (zm187: Instagram's
//             AverageBitRate for hvc1), H264EntropyMode for H.264 only
//   plist     the binary property list reader: booleans, integers of every width, reals of both widths without
//             floating point, strings (short and long), arrays, dictionaries, and lists cut short or malformed
//   set       eset's values and emul's dictionary taken into a session's properties; a value of the wrong kind refused
//   asked     what the device is asked: the bit rate and its mode, DataRateLimits' cap, the frame rate, the key frame
//             interval from frames, from seconds and from AllowTemporalCompression
//   answers   what ecop gives back
// No Apple file, no file of another project.
#include "../OneiOSCodecProps.h"
#include <stdio.h>
#include <string.h>

static int checks, failures;
#define CHECK(cond, ...) do { ++checks; if (!(cond)) { ++failures; fprintf(stderr, "FAIL %s:%d: ", __FILE__, __LINE__); \
                              fprintf(stderr, __VA_ARGS__); fputc('\n', stderr); } } while (0)

// A binary property list being written: objects in order, each a byte string; references are one byte.
struct list {
    uint8_t bytes[2048];
    uint32_t size;
    uint32_t offsets[64];
    uint32_t count;
};

static void list_start(struct list *l) {
    memset(l, 0, sizeof *l);
    memcpy(l->bytes, "bplist00", 8);
    l->size = 8;
}
static uint32_t list_object(struct list *l, const void *data, uint32_t n) {
    l->offsets[l->count] = l->size;
    memcpy(l->bytes + l->size, data, n);
    l->size += n;
    return l->count++;
}
static void be(uint8_t *out, uint64_t v, uint32_t n) {
    for (uint32_t i = 0; i < n; ++i) out[i] = (uint8_t)(v >> (8 * (n - 1 - i)));
}
static uint32_t list_bool(struct list *l, bool v) { const uint8_t b = v ? 0x09 : 0x08; return list_object(l, &b, 1); }
static uint32_t list_int(struct list *l, uint64_t v, uint32_t log2) {
    uint8_t b[17] = {(uint8_t)(0x10 | log2)};
    const uint32_t n = 1u << log2;
    if (n == 16) { memset(b + 1, (int64_t)v < 0 ? 0xff : 0, 8); be(b + 9, v, 8); }
    else be(b + 1, v, n);
    return list_object(l, b, 1 + n);
}
static uint32_t list_double(struct list *l, double v) {
    uint8_t b[9] = {0x23};
    uint64_t bits;
    memcpy(&bits, &v, 8);
    be(b + 1, bits, 8);
    return list_object(l, b, 9);
}
static uint32_t list_float(struct list *l, float v) {
    uint8_t b[5] = {0x22};
    uint32_t bits;
    memcpy(&bits, &v, 4);
    be(b + 1, bits, 4);
    return list_object(l, b, 5);
}
static uint32_t list_string(struct list *l, const char *s) {
    uint8_t b[300];
    const uint32_t n = (uint32_t)strlen(s);
    uint32_t at = 0;
    if (n < 15) b[at++] = (uint8_t)(0x50 | n);
    else { b[at++] = 0x5f; b[at++] = 0x10; b[at++] = (uint8_t)n; }
    memcpy(b + at, s, n);
    return list_object(l, b, at + n);
}
// An array (kind 0xa) of `count` references, or a dictionary (0xd) of `count` pairs: its keys, then its values.
static uint32_t list_refs(struct list *l, uint8_t kind, const uint32_t *refs, uint32_t count) {
    uint8_t b[80];
    const uint32_t n = kind == 0xd ? 2 * count : count;
    uint32_t at = 0;
    if (count < 15) b[at++] = (uint8_t)(kind << 4 | count);
    else { b[at++] = (uint8_t)(kind << 4 | 0x0f); b[at++] = 0x10; b[at++] = (uint8_t)count; }
    for (uint32_t i = 0; i < n; ++i) b[at++] = (uint8_t)refs[i];
    return list_object(l, b, at);
}
// The offset table (two bytes an offset) and the trailer; the list's size.
static uint32_t list_end(struct list *l, uint32_t top) {
    const uint32_t table = l->size;
    for (uint32_t i = 0; i < l->count; ++i) { be(l->bytes + l->size, l->offsets[i], 2); l->size += 2; }
    uint8_t trailer[32] = {0};
    trailer[6] = 2;
    trailer[7] = 1;
    be(trailer + 8, l->count, 8);
    be(trailer + 16, top, 8);
    be(trailer + 24, table, 8);
    memcpy(l->bytes + l->size, trailer, 32);
    l->size += 32;
    return l->size;
}

static void table(void) {
    // AVAssetWriterInput refuses a compression property the encoder's supported dictionary does not name
    // (+[AVAVVideoSettingsVideoOutputSettings _validateVideoCompressionProperties:againstSupportedPropertyDictionary:...]):
    // the keys of AVVideoAverageBitRateKey, AVVideoExpectedSourceFrameRateKey, AVVideoMaxKeyFrameIntervalKey,
    // AVVideoMaxKeyFrameIntervalDurationKey, AVVideoProfileLevelKey, AVVideoAllowFrameReorderingKey
    const char *usual[] = {"AverageBitRate", "ExpectedFrameRate", "MaxKeyFrameInterval", "MaxKeyFrameIntervalDuration",
                           "ProfileLevel", "AllowFrameReordering", "DataRateLimits"};
    for (unsigned i = 0; i < sizeof usual / sizeof usual[0]; ++i) {
        CHECK(oneios_codec_prop_index(usual[i], true) >= 0, "hvc1 lists %s", usual[i]);
        CHECK(oneios_codec_prop_index(usual[i], false) >= 0, "avc1 lists %s", usual[i]);
    }
    CHECK(oneios_codec_prop_index("AverageBitRate", true) == ONEIOS_PROP_AVERAGE_BIT_RATE, "the index is the enum's");
    CHECK(oneios_codec_prop_index("H264EntropyMode", false) == ONEIOS_PROP_H264_ENTROPY_MODE, "avc1 lists H264EntropyMode");
    CHECK(oneios_codec_prop_index("H264EntropyMode", true) == -1, "hvc1 does not");
    CHECK(oneios_codec_prop_index("MVHEVCVideoLayerIDs", true) == -1, "a property not listed");
    CHECK(oneios_codec_prop_index("", true) == -1, "no name");
    for (int i = 0; i < ONEIOS_PROP_COUNT; ++i) {
        const struct oneios_codec_prop *p = &oneios_codec_prop_table[i];
        CHECK(p->name && strlen(p->name) < 48 && strchr("nbea", p->kind), "entry %d", i);
        CHECK(oneios_codec_prop_index(p->name, false) == i, "%s is entry %d", p->name, i);
    }
}

static int64_t milli_of(struct list *l, uint32_t top) {
    struct oneios_plist pl;
    struct oneios_plist_value v;
    const uint32_t size = list_end(l, top);
    if (!oneios_plist_open(&pl, l->bytes, size) || !oneios_plist_object(&pl, pl.top, &v)) return -1;
    return v.kind == 'n' || v.kind == 'b' ? v.milli : -2;
}

static void plist(void) {
    struct list l;
    struct oneios_plist pl;
    struct oneios_plist_value v;
    list_start(&l); CHECK(milli_of(&l, list_bool(&l, true)) == 1000, "true");
    list_start(&l); CHECK(milli_of(&l, list_bool(&l, false)) == 0, "false");
    list_start(&l); CHECK(milli_of(&l, list_int(&l, 30, 0)) == 30000, "a 1-byte integer");
    list_start(&l); CHECK(milli_of(&l, list_int(&l, 60000, 1)) == 60000000, "a 2-byte integer");
    list_start(&l); CHECK(milli_of(&l, list_int(&l, 3500000, 2)) == 3500000000LL, "a 4-byte integer");
    list_start(&l); CHECK(milli_of(&l, list_int(&l, 12000000, 3)) == 12000000000LL, "an 8-byte integer");
    list_start(&l); CHECK(milli_of(&l, list_int(&l, (uint64_t)-5, 3)) == -5000, "a negative 8-byte integer");
    list_start(&l); CHECK(milli_of(&l, list_int(&l, 8000000, 4)) == 8000000000LL, "a 16-byte integer");
    list_start(&l); CHECK(milli_of(&l, list_int(&l, UINT64_C(0x7fffffffffffffff), 3)) == INT64_MAX, "a huge integer saturates");
    list_start(&l); CHECK(milli_of(&l, list_double(&l, 30.0)) == 30000, "30.0");
    list_start(&l); CHECK(milli_of(&l, list_double(&l, 29.97)) == 29970, "29.97");
    list_start(&l); CHECK(milli_of(&l, list_double(&l, 59.94)) == 59940, "59.94");
    list_start(&l); CHECK(milli_of(&l, list_double(&l, 0.5)) == 500, "0.5");
    list_start(&l); CHECK(milli_of(&l, list_double(&l, 0.0004)) == 0, "0.0004 rounds to 0");
    list_start(&l); CHECK(milli_of(&l, list_double(&l, 0.0005)) == 1, "0.0005 rounds to 0.001");
    list_start(&l); CHECK(milli_of(&l, list_double(&l, 0.0)) == 0, "0.0");
    list_start(&l); CHECK(milli_of(&l, list_double(&l, -2.25)) == -2250, "-2.25");
    list_start(&l); CHECK(milli_of(&l, list_double(&l, 6500000.0)) == 6500000000LL, "6.5e6");
    list_start(&l); CHECK(milli_of(&l, list_double(&l, 1e300)) == INT64_MAX, "1e300 saturates");
    list_start(&l); CHECK(milli_of(&l, list_double(&l, 1e-320)) == 0, "a denormal");
    list_start(&l); CHECK(milli_of(&l, list_double(&l, 0.0 / 0.0)) == 0, "a NaN is 0");
    list_start(&l); CHECK(milli_of(&l, list_float(&l, 30.0f)) == 30000, "30.0f");
    list_start(&l); CHECK(milli_of(&l, list_float(&l, 23.976f)) == 23976, "23.976f");
    list_start(&l); CHECK(milli_of(&l, list_float(&l, 3.0e10f)) == 30000001024000LL, "3e10f is not saturated");
    // strings, short and long
    char text[64];
    list_start(&l);
    uint32_t size = list_end(&l, list_string(&l, "HEVC_Main_AutoLevel"));
    CHECK(oneios_plist_open(&pl, l.bytes, size) && oneios_plist_string(&pl, pl.top, text, sizeof text) &&
          !strcmp(text, "HEVC_Main_AutoLevel"), "a string of 19");
    CHECK(!oneios_plist_string(&pl, pl.top, text, 19), "a string that does not fit");
    list_start(&l);
    size = list_end(&l, list_string(&l, "CABAC"));
    CHECK(oneios_plist_open(&pl, l.bytes, size) && oneios_plist_string(&pl, pl.top, text, sizeof text) && !strcmp(text, "CABAC"),
          "a string of 5");
    // an array and a dictionary
    list_start(&l);
    uint32_t refs[4] = {list_int(&l, 1000000, 2), list_double(&l, 1.0)};
    size = list_end(&l, list_refs(&l, 0xa, refs, 2));
    CHECK(oneios_plist_open(&pl, l.bytes, size) && oneios_plist_object(&pl, pl.top, &v) && v.kind == 'a' && v.length == 2 &&
          oneios_plist_ref(&pl, &v, 0) == refs[0] && oneios_plist_ref(&pl, &v, 1) == refs[1], "an array of two");
    list_start(&l);
    refs[0] = list_string(&l, "AverageBitRate");
    refs[1] = list_string(&l, "RealTime");
    refs[2] = list_int(&l, 5000000, 2);
    refs[3] = list_bool(&l, true);
    size = list_end(&l, list_refs(&l, 0xd, refs, 2));
    CHECK(oneios_plist_open(&pl, l.bytes, size) && oneios_plist_object(&pl, pl.top, &v) && v.kind == 'd' && v.length == 2 &&
          oneios_plist_ref(&pl, &v, 1) == refs[1] && oneios_plist_ref(&pl, &v, 2) == refs[2], "a dictionary of two");
    // malformed: every shorter list, and every byte of the trailer and of the top object's start changed, is refused or
    // read inside its bytes (the sanitizers watch the reads)
    uint8_t copy[2048];
    for (uint32_t cut = 0; cut < size; ++cut) {
        memcpy(copy, l.bytes, cut);
        if (oneios_plist_open(&pl, copy, cut)) {
            for (uint64_t i = 0; i < pl.objects && i < 64; ++i) {
                if (!oneios_plist_object(&pl, i, &v) || (v.kind != 'a' && v.kind != 'd')) continue;
                for (uint32_t k = 0; k < (v.kind == 'd' ? 2 * v.length : v.length); ++k) (void)oneios_plist_ref(&pl, &v, k);
            }
        }
    }
    for (uint32_t at = 8; at < size; ++at) {
        for (int bit = 0; bit < 8; ++bit) {
            memcpy(copy, l.bytes, size);
            copy[at] ^= (uint8_t)(1 << bit);
            if (!oneios_plist_open(&pl, copy, size)) continue;
            for (uint64_t i = 0; i < pl.objects && i < 300; ++i) {
                if (!oneios_plist_object(&pl, i, &v)) continue;
                if (v.kind == 's') (void)oneios_plist_string(&pl, i, text, sizeof text);
                if (v.kind != 'a' && v.kind != 'd') continue;
                for (uint32_t k = 0; k < (v.kind == 'd' ? 2 * v.length : v.length) && k < 4096; ++k)
                    (void)oneios_plist_ref(&pl, &v, k);
            }
        }
    }
    CHECK(!oneios_plist_open(&pl, NULL, 0) && !oneios_plist_open(&pl, (const uint8_t *)"bplist00", 8), "no list");
    // an object index outside the list
    list_start(&l);
    size = list_end(&l, list_int(&l, 1, 0));
    CHECK(oneios_plist_open(&pl, l.bytes, size) && !oneios_plist_object(&pl, 1, &v) && !oneios_plist_object(&pl, 1u << 30, &v),
          "an object outside the list");
}

// eset: one value.
static int set_one(struct oneios_codec_props *p, bool hevc, const char *name, struct list *l, uint32_t top) {
    struct oneios_plist pl;
    const uint32_t size = list_end(l, top);
    if (!oneios_plist_open(&pl, l->bytes, size)) return -2;
    return oneios_codec_prop_set(p, hevc, name, &pl, pl.top);
}

static void set_and_asked(void) {
    struct oneios_codec_props p;
    struct oneios_codec_asked a;
    struct list l;
    memset(&p, 0, sizeof p);
    oneios_codec_props_asked(&p, &a);
    CHECK(!a.bitrate && !a.cbr && !a.fps && a.gop == -1, "nothing set: nothing asked");
    // Instagram's kind of settings (hvc1, 720x1280): a bit rate, a frame rate, a key frame interval, a profile
    list_start(&l);
    CHECK(set_one(&p, true, "AverageBitRate", &l, list_int(&l, 3500000, 2)) == ONEIOS_PROP_AVERAGE_BIT_RATE, "AverageBitRate");
    list_start(&l);
    CHECK(set_one(&p, true, "ExpectedFrameRate", &l, list_double(&l, 30.0)) == ONEIOS_PROP_EXPECTED_FRAME_RATE, "ExpectedFrameRate");
    list_start(&l);
    CHECK(set_one(&p, true, "MaxKeyFrameInterval", &l, list_int(&l, 60, 0)) == ONEIOS_PROP_MAX_KEY_INTERVAL, "MaxKeyFrameInterval");
    list_start(&l);
    CHECK(set_one(&p, true, "ProfileLevel", &l, list_string(&l, "HEVC_Main_AutoLevel")) == ONEIOS_PROP_PROFILE_LEVEL, "ProfileLevel");
    list_start(&l);
    CHECK(set_one(&p, true, "AllowFrameReordering", &l, list_bool(&l, true)) == ONEIOS_PROP_ALLOW_REORDERING, "AllowFrameReordering");
    oneios_codec_props_asked(&p, &a);
    CHECK(a.bitrate == 3500000 && !a.cbr && a.fps == 30 && a.gop == 60, "asked: %u bps cbr %u, %u fps, gop %d", a.bitrate, a.cbr,
          a.fps, a.gop);
    CHECK(oneios_codec_prop_number(&p, ONEIOS_PROP_AVERAGE_BIT_RATE) == 3500000, "ecop: the bit rate set");
    CHECK(oneios_codec_prop_number(&p, ONEIOS_PROP_ALLOW_REORDERING) == 0, "ecop: no reordering, whatever was set");
    CHECK(!strcmp(oneios_codec_prop_text(&p, ONEIOS_PROP_PROFILE_LEVEL, true), "HEVC_Main_AutoLevel"), "ecop: the profile set");
    // not listed, the wrong kind, the wrong codec: nothing kept
    const uint32_t before = p.set;
    list_start(&l);
    CHECK(set_one(&p, true, "MVHEVCVideoLayerIDs", &l, list_int(&l, 1, 0)) == -1, "a property not listed");
    list_start(&l);
    CHECK(set_one(&p, true, "AverageBitRate", &l, list_string(&l, "fast")) == -1, "a string for a number");
    list_start(&l);
    CHECK(set_one(&p, true, "ProfileLevel", &l, list_int(&l, 3, 0)) == -1, "a number for an enumeration");
    list_start(&l);
    CHECK(set_one(&p, true, "H264EntropyMode", &l, list_string(&l, "CABAC")) == -1, "H264EntropyMode of hvc1");
    list_start(&l);
    CHECK(set_one(&p, true, "ProfileLevel", &l,
                  list_string(&l, "a profile and level name far longer than any that VideoToolbox has")) == -1, "a long name");
    oneios_codec_props_asked(&p, &a);
    CHECK(p.set == before && a.bitrate == 3500000, "nothing changed");
    // a real frame rate, the key frames by seconds at that rate, the smaller of the two intervals
    list_start(&l);
    set_one(&p, true, "ExpectedFrameRate", &l, list_double(&l, 59.94));
    list_start(&l);
    CHECK(set_one(&p, true, "MaxKeyFrameIntervalDuration", &l, list_double(&l, 0.5)) == ONEIOS_PROP_MAX_KEY_DURATION, "seconds");
    oneios_codec_props_asked(&p, &a);
    CHECK(a.fps == 60 && a.gop == 30, "0.5 s at 60 fps: %u fps, gop %d", a.fps, a.gop);
    list_start(&l);
    set_one(&p, true, "MaxKeyFrameInterval", &l, list_int(&l, 12, 0));
    oneios_codec_props_asked(&p, &a);
    CHECK(a.gop == 12, "the smaller interval: %d", a.gop);
    // MaxKeyFrameInterval 0 is "the encoder's own", not key frames only
    list_start(&l);
    set_one(&p, true, "MaxKeyFrameInterval", &l, list_int(&l, 0, 0));
    oneios_codec_props_asked(&p, &a);
    CHECK(a.gop == 30, "interval 0 leaves the duration's: %d", a.gop);
    list_start(&l);
    set_one(&p, true, "MaxKeyFrameIntervalDuration", &l, list_int(&l, 0, 0));
    oneios_codec_props_asked(&p, &a);
    CHECK(a.gop == -1, "both 0: not asked: %d", a.gop);
    list_start(&l);
    CHECK(set_one(&p, true, "AllowTemporalCompression", &l, list_bool(&l, false)) == ONEIOS_PROP_ALLOW_TEMPORAL, "temporal");
    oneios_codec_props_asked(&p, &a);
    CHECK(a.gop == 1 && oneios_codec_prop_number(&p, ONEIOS_PROP_ALLOW_TEMPORAL) == 0, "key frames only: %d", a.gop);
    // DataRateLimits caps the average; alone it is the bit rate; an empty array takes the cap away
    list_start(&l);
    uint32_t refs[4] = {list_int(&l, 250000, 2), list_double(&l, 1.0), list_int(&l, 1000000, 2), list_int(&l, 10, 0)};
    CHECK(set_one(&p, true, "DataRateLimits", &l, list_refs(&l, 0xa, refs, 4)) == ONEIOS_PROP_DATA_RATE_LIMITS, "limits");
    oneios_codec_props_asked(&p, &a);
    CHECK(p.limit_bps == 800000 && a.bitrate == 800000, "the tighter pair caps 3.5 Mbit/s: %lld, %u", (long long)p.limit_bps,
          a.bitrate);
    list_start(&l);
    set_one(&p, true, "AverageBitRate", &l, list_int(&l, 500000, 2));
    oneios_codec_props_asked(&p, &a);
    CHECK(a.bitrate == 500000, "an average below the cap stays: %u", a.bitrate);
    list_start(&l);
    CHECK(set_one(&p, true, "DataRateLimits", &l, list_refs(&l, 0xa, refs, 0)) == ONEIOS_PROP_DATA_RATE_LIMITS, "no limits");
    list_start(&l);
    set_one(&p, true, "AverageBitRate", &l, list_int(&l, 0, 0));
    oneios_codec_props_asked(&p, &a);
    CHECK(!p.limit_bps && !a.bitrate, "no cap and no average: not asked: %u", a.bitrate);
    list_start(&l);
    refs[0] = list_string(&l, "bytes");
    CHECK(set_one(&p, true, "DataRateLimits", &l, list_refs(&l, 0xa, refs, 2)) == -1, "limits that are no numbers");
    // ConstantBitRate: the mode CBR, before the average
    list_start(&l);
    set_one(&p, true, "AverageBitRate", &l, list_int(&l, 4000000, 2));
    list_start(&l);
    CHECK(set_one(&p, true, "ConstantBitRate", &l, list_int(&l, 2000000, 2)) == ONEIOS_PROP_CONSTANT_BIT_RATE, "constant");
    oneios_codec_props_asked(&p, &a);
    CHECK(a.bitrate == 2000000 && a.cbr == 1, "constant: %u cbr %u", a.bitrate, a.cbr);
    // out of range values are clamped, never wrapped
    list_start(&l);
    set_one(&p, true, "ConstantBitRate", &l, list_int(&l, 0, 0));
    list_start(&l);
    set_one(&p, true, "AverageBitRate", &l, list_double(&l, 1e30));
    list_start(&l);
    set_one(&p, true, "ExpectedFrameRate", &l, list_double(&l, 1e9));
    list_start(&l);
    set_one(&p, true, "MaxKeyFrameIntervalDuration", &l, list_double(&l, 1e30));
    list_start(&l);
    set_one(&p, true, "AllowTemporalCompression", &l, list_bool(&l, true));
    oneios_codec_props_asked(&p, &a);
    CHECK(a.bitrate == 0x7fffffffu && !a.cbr && a.fps == 240 && a.gop == 0x7fffffff, "clamped: %u, %u fps, gop %d", a.bitrate,
          a.fps, a.gop);
    list_start(&l);
    set_one(&p, true, "AverageBitRate", &l, list_int(&l, (uint64_t)-5, 3));
    list_start(&l);
    set_one(&p, true, "ExpectedFrameRate", &l, list_double(&l, -30.0));
    oneios_codec_props_asked(&p, &a);
    CHECK(!a.bitrate && !a.fps, "negative values: not asked");

    // emul: a dictionary of several, as VTSessionSetProperties sends it; H.264's entropy mode
    struct oneios_codec_props q;
    struct oneios_plist pl;
    struct oneios_plist_value d;
    memset(&q, 0, sizeof q);
    list_start(&l);
    uint32_t pairs[8] = {list_string(&l, "AverageBitRate"), list_string(&l, "H264EntropyMode"), list_string(&l, "RealTime"),
                         list_string(&l, "NotAProperty"), list_int(&l, 6000000, 2), list_string(&l, "CAVLC"),
                         list_bool(&l, true), list_int(&l, 7, 0)};
    const uint32_t size = list_end(&l, list_refs(&l, 0xd, pairs, 4));
    int kept = 0;
    CHECK(oneios_plist_open(&pl, l.bytes, size) && oneios_plist_object(&pl, pl.top, &d) && d.kind == 'd', "emul's dictionary");
    for (uint32_t i = 0; i < d.length; ++i) {
        char name[64];
        if (!oneios_plist_string(&pl, oneios_plist_ref(&pl, &d, i), name, sizeof name)) continue;
        if (oneios_codec_prop_set(&q, false, name, &pl, oneios_plist_ref(&pl, &d, d.length + i)) >= 0) ++kept;
    }
    oneios_codec_props_asked(&q, &a);
    CHECK(kept == 3 && a.bitrate == 6000000 && a.fps == 0 && a.gop == -1, "emul: %d kept, %u bps", kept, a.bitrate);
    CHECK(!strcmp(oneios_codec_prop_text(&q, ONEIOS_PROP_H264_ENTROPY_MODE, false), "CAVLC"), "the entropy mode set");
    // ecop of what was not set: the encoder's own
    memset(&q, 0, sizeof q);
    CHECK(oneios_codec_prop_number(&q, ONEIOS_PROP_AVERAGE_BIT_RATE) == 0 && oneios_codec_prop_number(&q, ONEIOS_PROP_REAL_TIME) == 1 &&
          oneios_codec_prop_number(&q, ONEIOS_PROP_ALLOW_TEMPORAL) == 1 && oneios_codec_prop_number(&q, ONEIOS_PROP_ALLOW_REORDERING) == 0,
          "ecop: the numbers and booleans not set");
    CHECK(!strcmp(oneios_codec_prop_text(&q, ONEIOS_PROP_PROFILE_LEVEL, true), "HEVC_Main_AutoLevel") &&
          !strcmp(oneios_codec_prop_text(&q, ONEIOS_PROP_PROFILE_LEVEL, false), "H264_High_AutoLevel") &&
          !strcmp(oneios_codec_prop_text(&q, ONEIOS_PROP_H264_ENTROPY_MODE, false), "CABAC"), "ecop: the enumerations not set");
}

int main(void) {
    table();
    plist();
    set_and_asked();
    printf("test_props: %d checks, %d failures\n", checks, failures);
    return failures != 0;
}
