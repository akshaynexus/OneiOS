// Written with `oneios-tool kernel gen codec` (2026-12-12): no Python original.
/// DroidVMVTHost.cpp's lines that change for the encoder's properties; applied after staged/codec.rs and
/// staged/codec_decode.rs (some anchors are lines those edits wrote).
///
/// 13. The encoder's properties (2026-12-12, zm187). Instagram's Story camera ended about 1.5 s after its preview
///    began, every time: `*** -[AVAssetWriterInput initWithMediaType:outputSettings:sourceFormatHint:] Compression
///    property AverageBitRate is not supported for video codec type hvc1`. AVFoundation checks every key of the output
///    settings' AVVideoCompressionPropertiesKey against the encoder's supported property dictionary
///    (`+[AVAVVideoSettingsVideoOutputSettings _validateVideoCompressionProperties:againstSupportedPropertyDictionary:
///    forCodecType:exceptionReason:]`, 24B156's AVFCore: a key not in it raises that exception; a key in it is checked
///    against its SupportedValueList, its minimum and maximum, and a read-only one against its one value). The
///    dictionary is the paravirtualized encoder's `esup` answer, and upstream's names
///    UsingHardwareAcceleratedVideoEncoder alone, so no app's bit rate, frame rate, key frame interval or profile
///    could be set, and `eset`/`emul` were answered 0 and dropped (a recording's bit rate was the device's own).
///    Now:
///      esup  lists OneiOSCodecProps.h's table beside UsingHardwareAcceleratedVideoEncoder, each {PropertyType,
///            ReadWriteStatus ReadWrite} with no value list or range (AVFoundation then takes any value):
///            AverageBitRate, ConstantBitRate, DataRateLimits, ExpectedFrameRate, MaxKeyFrameInterval,
///            MaxKeyFrameIntervalDuration, AllowFrameReordering, AllowTemporalCompression, ProfileLevel, RealTime,
///            MaximizePowerEfficiency, PrioritizeEncodingSpeedOverQuality, and for H.264 H264EntropyMode.
///      eset  (,key ,val) and emul (,pro, a dictionary), as 24B156's ParavirtualizedVideoEncoder_SetProperty and
///            vtParavirtualizationHostEncoderSession_HandleEncoderSetProperties write and read them: the listed ones
///            are kept in the session (oneios_codec_prop_set) and what they ask is given to the device as V4L2
///            controls (giveProperties: VIDIOC_S_PARM the frame rate, V4L2_CID_MPEG_VIDEO_BITRATE_MODE,
///            V4L2_CID_MPEG_VIDEO_GOP_SIZE, V4L2_CID_MPEG_VIDEO_BITRATE), which xnuhost's encoder gives MediaCodec
///            (runtime/bridges/encoder: at the session's first picture, the bit rate later too). Given at once when
///            the device is open, and again at every open (esta, a 10-bit first picture). A tile session (HEIC) keeps
///            its properties and gives the device none: its pictures are coded at constant quality.
///      ecop  answers a listed property with what was set, or the encoder's own (oneios_codec_prop_number, _text).
///    oneios_codec_props_counts[] counts the properties kept, the sets of names not listed or of another kind, and the
///    times a session's asks went to the device (OneiOSCodec.c's properties line); each such time writes a session
///    line (`encoder session N asks the device: ...`). Boot argument oneios-codec-props=0: esup, eset, emul and ecop as
///    before.
pub const CODEC_PROPS: &[(&str, &str)] = &[
    (
        "extern \"C\" { volatile uint32_t oneios_codec_coded[2]; uint32_t oneios_codec_keep_coded = 1; }\n",
        r#"extern "C" { volatile uint32_t oneios_codec_coded[2]; uint32_t oneios_codec_keep_coded = 1; }
// OneiOS (kernel gen codec, edit 13, 2026-12-12): the encoder's properties (OneiOSCodecProps.h, host-tested): kept,
// not listed or of another kind, sessions' asks given to the device; 0 in oneios_codec_props_on (boot argument
// oneios-codec-props=0) lists UsingHardwareAcceleratedVideoEncoder alone and drops every set, as before.
#include "OneiOSCodecProps.h"
extern "C" { volatile uint32_t oneios_codec_props_counts[3]; uint32_t oneios_codec_props_on = 1; }
"#,
    ),
    (
        "    int32_t tileOpenError = 0;\n",
        r#"    int32_t tileOpenError = 0;
    // OneiOS (kernel gen codec, edit 13): the properties set (eset, emul) and what of them the device was given last.
    oneios_codec_props props = {};
    oneios_codec_asked propsGiven = {0, 0, 0, -1};
"#,
    ),
    (
        "int openEncoder(Session *s, uint32_t width, uint32_t height, bool tiles, bool tenBit, bool announce);\n",
        r#"int openEncoder(Session *s, uint32_t width, uint32_t height, bool tiles, bool tenBit, bool announce);

// OneiOS (kernel gen codec, edit 13): what the session's properties ask, to the open device: only what changed since
// it was given last. VIDIOC_S_PARM (22) and VIDIOC_S_CTRL (28) of virtio-media; a struct v4l2_streamparm is 204 bytes
// (the type, then v4l2_outputparm: capability, outputmode, timeperframe). A tile session gives none.
void giveProperties(Session *s) {
    enum : uint32_t { IocSParm = 22, IocSCtrl = 28, CidGopSize = 0x009909cb, CidBitrateMode = 0x009909ce, CidBitrate = 0x009909cf };
    if (!s->open || !s->encoder || s->tiles) return;
    oneios_codec_asked asked;
    oneios_codec_props_asked(&s->props, &asked);
    bool changed = false;
    auto control = [&](uint32_t id, uint32_t value) {
        uint32_t c[2] = {id, value};
        const int r = ioctl(s, IocSCtrl, c, sizeof c, sizeof c);
        if (r) failed(110, r);
        changed = true;
    };
    if (asked.fps && asked.fps != s->propsGiven.fps) {
        uint32_t parm[51] = {TypeOutputMplane, 0, 0, 1, asked.fps};
        const int r = ioctl(s, IocSParm, parm, sizeof parm, sizeof parm);
        if (r) failed(111, r);
        changed = true;
    }
    if (asked.cbr != s->propsGiven.cbr) control(CidBitrateMode, asked.cbr ? 1 : 0);   // V4L2_MPEG_VIDEO_BITRATE_MODE_CBR, _VBR
    if (asked.gop >= 0 && asked.gop != s->propsGiven.gop) control(CidGopSize, uint32_t(asked.gop));
    if (asked.bitrate && asked.bitrate != s->propsGiven.bitrate) control(CidBitrate, asked.bitrate);
    if (!changed) return;
    s->propsGiven = asked;
    oneios_codec_props_counts[2] = oneios_codec_props_counts[2] + 1;
    trace("encoder session %u asks the device: %u bit/s%s, %u fps, key frames every %d (0, -1: its own)", s->v4l2, asked.bitrate,
          asked.cbr ? " constant" : "", asked.fps, asked.gop);
}

void countProperty(int index) {
    const int slot = index >= 0 ? 0 : 1;
    oneios_codec_props_counts[slot] = oneios_codec_props_counts[slot] + 1;
}

// eset: one property (,key its name, ,val its value, both property lists).
void setEncoderProperty(Session *s, const uint8_t *m, uint32_t n) {
    Param key, value;
    char name[96] = "";
    oneios_plist list;
    if (!param(m, n, cc(",key"), key) || !plistString(key.value, key.size, name, sizeof name) ||
        !param(m, n, cc(",val"), value) || !oneios_plist_open(&list, value.value, value.size)) return;
    countProperty(oneios_codec_prop_set(&s->props, hevcSession(s), name, &list, list.top));
    giveProperties(s);
}

// emul: several (,pro a dictionary of them).
void setEncoderProperties(Session *s, const uint8_t *m, uint32_t n) {
    Param all;
    oneios_plist list;
    oneios_plist_value dictionary;
    if (!param(m, n, cc(",pro"), all) || !oneios_plist_open(&list, all.value, all.size) ||
        !oneios_plist_object(&list, list.top, &dictionary) || dictionary.kind != 'd') return;
    for (uint32_t i = 0; i < dictionary.length; ++i) {
        char name[96];
        if (!oneios_plist_string(&list, oneios_plist_ref(&list, &dictionary, i), name, sizeof name)) continue;
        countProperty(oneios_codec_prop_set(&s->props, hevcSession(s), name, &list,
                                            oneios_plist_ref(&list, &dictionary, dictionary.length + i)));
    }
    giveProperties(s);
}

// ecop of a listed property: what was set, or the encoder's own. False for a name not listed (the caller answers).
bool copyEncoderProperty(Client *c, const Header &h, const Session *s, const char *name) {
    const bool hevc = hevcSession(s);
    const int index = oneios_codec_prop_index(name, hevc);
    if (index < 0) return false;
    Plist *p = new Plist();
    if (!p) return false;
    uint8_t buffer[256];
    int value = -1;
    switch (oneios_codec_prop_table[index].kind) {
    case 'n': value = p->integer(oneios_codec_prop_number(&s->props, index)); break;
    case 'b': value = p->boolean(oneios_codec_prop_number(&s->props, index) != 0); break;
    case 'e': value = p->string(oneios_codec_prop_text(&s->props, index, hevc)); break;
    default: {
        // DataRateLimits: the tightest pair as bytes a second, or no pair
        int pair[2] = {-1, -1};
        const bool limited = oneios_codec_prop_is_set(&s->props, index) && s->props.limit_bps > 0;
        if (limited) { pair[0] = p->integer(s->props.limit_bps / 8); pair[1] = p->integer(1); }
        value = p->array(pair, limited ? 2 : 0);
        break;
    }
    }
    Writer w(buffer, sizeof buffer);
    w.header(h.type, FlagReply, h.uuid, h.request);
    w.s32(cc(",err"), 0);
    w.plist(cc(",val"), *p, value);
    const bool sent = w.ok() && sendToGuest(c, w, buffer);
    delete p;
    return sent;
}

// esup of an encoder session: UsingHardwareAcceleratedVideoEncoder (read only) and OneiOSCodecProps.h's table, each
// {PropertyType, ReadWriteStatus} (an array's has no type name). False when it was not sent (the caller answers as before).
bool encoderSupportedProperties(Client *c, const Header &h, const Session *s) {
    enum : uint32_t { Bytes = 2048 };
    Plist *p = new Plist();
    uint8_t *buffer = static_cast<uint8_t *>(IOMallocZero(Bytes));
    bool sent = false;
    if (p && buffer) {
        const bool hevc = hevcSession(s);
        const int typeKey = p->string("PropertyType"), statusKey = p->string("ReadWriteStatus");
        const int readWrite = p->string("ReadWrite"), readOnly = p->string("ReadOnly");
        const int boolean = p->string("Boolean"), number = p->string("Number"), enumeration = p->string("Enumeration");
        int names[ONEIOS_PROP_COUNT + 1], values[ONEIOS_PROP_COUNT + 1];
        uint32_t count = 0;
        const int keys[2] = {statusKey, typeKey};
        const int hardware[2] = {readOnly, boolean};
        names[count] = p->string("UsingHardwareAcceleratedVideoEncoder");
        values[count++] = p->dict(keys, hardware, 2);
        for (int i = 0; i < ONEIOS_PROP_COUNT; ++i) {
            if (!oneios_codec_prop_listed(i, hevc)) continue;
            const char kind = oneios_codec_prop_table[i].kind;
            const int entry[2] = {readWrite, kind == 'n' ? number : kind == 'b' ? boolean : enumeration};
            names[count] = p->string(oneios_codec_prop_table[i].name);
            values[count++] = p->dict(keys, entry, kind == 'a' ? 1 : 2);
        }
        const int supported = p->dict(names, values, count);
        Writer w(buffer, Bytes);
        w.header(h.type, FlagReply, h.uuid, h.request);
        w.s32(cc(",err"), 0);
        w.plist(cc(",sup"), *p, supported);
        sent = w.ok() && sendToGuest(c, w, buffer);
    }
    if (buffer) IOFree(buffer, Bytes);
    delete p;
    return sent;
}
"#,
    ),
    (
        "    if (r) { failed(92, r); return -12911; }\n",
        r#"    if (r) { failed(92, r); return -12911; }
    // OneiOS (kernel gen codec, edit 13): the session's properties to the newly opened device, before it streams.
    s->propsGiven = {0, 0, 0, -1};
    giveProperties(s);
"#,
    ),
    (
        "    case cc(\"eset\"): case cc(\"emul\"): case cc(\"epfr\"):\n        replyStatus(c, h, 0);\n        break;\n",
        r#"    case cc("eset"): case cc("emul"): case cc("epfr"):
        // OneiOS (kernel gen codec, edit 13): an encoder's properties kept and given to the device.
        if (s && s->encoder && oneios_codec_props_on) {
            if (h.type == cc("eset")) setEncoderProperty(s, m, n);
            else if (h.type == cc("emul")) setEncoderProperties(s, m, n);
        }
        replyStatus(c, h, 0);
        break;
"#,
    ),
    (
        "    case cc(\"dsup\"): case cc(\"esup\"):\n        supportedProperties(c, h);\n        break;\n",
        r#"    case cc("dsup"): case cc("esup"):
        // OneiOS (kernel gen codec, edit 13): an encoder session lists the properties it takes.
        if (h.type == cc("esup") && s && s->encoder && oneios_codec_props_on && encoderSupportedProperties(c, h, s)) break;
        supportedProperties(c, h);
        break;
"#,
    ),
    (
        "        if (param(m, n, cc(\",key\"), key)) plistString(key.value, key.size, name, sizeof name);\n",
        r#"        if (param(m, n, cc(",key"), key)) plistString(key.value, key.size, name, sizeof name);
        // OneiOS (kernel gen codec, edit 13): a listed property of an encoder session is answered with its value.
        if (h.type == cc("ecop") && s && s->encoder && oneios_codec_props_on && copyEncoderProperty(c, h, s, name)) break;
"#,
    ),
];
