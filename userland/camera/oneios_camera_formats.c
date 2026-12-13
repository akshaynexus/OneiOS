/*
 * SPDX-License-Identifier: MIT
 *
 * CMCapture 27's stream format rule (oneios_camera_formats.h). Each test below is one compare of
 * csu_resolveFormatIndexForNamedStreamFormat (24A446, CMCapture 0x1b07b7644): the format's value against the
 * named format's, with the default the resolver gives a key that is not there.
 */
#include "oneios_camera_formats.h"
#include "oneios_camera_abi.h"
#include <math.h>
#include <stdio.h>
#include <string.h>

static int
sifr_factor(const struct ocf_params *p)
{
	/* the named format's factor: SIFRBinningFactor, else 2 when binned and 1 when not (0x1b07b77b8..77cc) */
	return p->sifr_bf != 0 ? p->sifr_bf : p->binned ? 2 : 1;
}

void
ocf_format_for(const struct ocf_params *p, struct ocf_format *f)
{
	*f = (struct ocf_format){ 0 };
	f->sensor_w = p->sensor_w > 0 ? p->sensor_w : 1920;
	f->sensor_h = p->sensor_h > 0 ? p->sensor_h : 1080;
	if (p->fes && p->fes_w > 0 && p->fes_h > 0) {
		f->fes_out_w = p->fes_w;
		f->fes_out_h = p->fes_h;
	} else if (p->fes) {
		/* FES without a size: any front-end scaler output matches; the sensor's own size is one */
		f->fes_out_w = f->sensor_w;
		f->fes_out_h = f->sensor_h;
	}
	f->binned = p->binned;
	f->hdr_mode = p->hdr ? 1 : 0;
	f->max_fps = p->max_fps > 0 ? p->max_fps : 30;
	f->sifr = p->sifr;
	f->sifr_bf = p->sifr ? sifr_factor(p) : 0;
	f->qbf = p->qbf;
	f->mid_sync = p->mid_sync;
	f->signing = p->signing;
}

bool
ocf_matches(const struct ocf_params *p, const struct ocf_format *f)
{
	bool has_fes = f->fes_out_h > 0 && f->fes_out_w > 0;
	int want_qbf;

	if (f->experimental) {
		return false;                   /* skipped, counted (0x1b07b7900..7918) */
	}
	if (f->sensor_w != p->sensor_w || f->sensor_h != p->sensor_h) {
		return false;
	}
	if (f->binned != p->binned) {
		return false;
	}
	/* the quadra binning factor: none on either side, or the format's equal to the named one's (2 when it has none) */
	want_qbf = f->qbf == 0 ? p->qbf : p->qbf != 0 ? p->qbf : 2;
	if (f->qbf != want_qbf) {
		return false;
	}
	if ((f->hdr_mode > 0) != p->hdr) {
		return false;
	}
	if (has_fes != p->fes) {
		return false;
	}
	if (has_fes && p->fes_w >= 1 && p->fes_h >= 1 && (f->fes_out_w != p->fes_w || f->fes_out_h != p->fes_h)) {
		return false;
	}
	if (p->max_fps >= 1 && f->max_fps != p->max_fps) {
		return false;
	}
	if (p->sifr && f->sifr) {
		if (sifr_factor(p) != (f->sifr_bf > 1 ? f->sifr_bf : 1)) {
			return false;
		}
	} else if (f->sifr != p->sifr) {
		return false;
	}
	return f->signing == p->signing && f->mid_sync == p->mid_sync;
}

bool
ocf_same(const struct ocf_format *a, const struct ocf_format *b)
{
	return a->sensor_w == b->sensor_w && a->sensor_h == b->sensor_h && a->fes_out_w == b->fes_out_w &&
	    a->fes_out_h == b->fes_out_h && a->binned == b->binned && a->hdr_mode == b->hdr_mode && a->max_fps == b->max_fps &&
	    a->sifr == b->sifr && a->sifr_bf == b->sifr_bf && a->qbf == b->qbf && a->mid_sync == b->mid_sync &&
	    a->signing == b->signing && a->experimental == b->experimental;
}

/* ---- the keys by name, and the companions (oneios_camera_formats.h) ---- */
static const struct {
	const char *name;
	unsigned bit;
} keys[] = {
	{ "SensorWidth", OCF_HAS_SENSOR_W }, { "SensorHeight", OCF_HAS_SENSOR_H }, { "FES", OCF_HAS_FES },
	{ "FESWidth", OCF_HAS_FES_W }, { "FESHeight", OCF_HAS_FES_H }, { "Binned", OCF_HAS_BINNED }, { "HDR", OCF_HAS_HDR },
	{ "MaxFrameRate", OCF_HAS_MAX_FPS }, { "SIFREnabled", OCF_HAS_SIFR }, { "SIFRBinningFactor", OCF_HAS_SIFR_BF },
	{ "QuadraBinningFactor", OCF_HAS_QBF }, { "OptimizedForMidFrameSynchronization", OCF_HAS_MID_SYNC },
	{ "SecureSigningFaceIDSupported", OCF_HAS_SIGNING }, { "Unsupported", OCF_HAS_UNSUPPORTED },
};

unsigned
ocf_key_bit(const char *name)
{
	for (unsigned i = 0; name != NULL && i < sizeof(keys) / sizeof(keys[0]); i++) {
		if (strcmp(keys[i].name, name) == 0) {
			return keys[i].bit;
		}
	}
	return 0;
}

static int *
int_field(struct ocf_params *p, unsigned bit)
{
	switch (bit) {
	case OCF_HAS_SENSOR_W: return &p->sensor_w;
	case OCF_HAS_SENSOR_H: return &p->sensor_h;
	case OCF_HAS_FES_W: return &p->fes_w;
	case OCF_HAS_FES_H: return &p->fes_h;
	case OCF_HAS_MAX_FPS: return &p->max_fps;
	case OCF_HAS_SIFR_BF: return &p->sifr_bf;
	case OCF_HAS_QBF: return &p->qbf;
	default: return NULL;
	}
}

static bool *
bool_field(struct ocf_params *p, unsigned bit)
{
	switch (bit) {
	case OCF_HAS_FES: return &p->fes;
	case OCF_HAS_BINNED: return &p->binned;
	case OCF_HAS_HDR: return &p->hdr;
	case OCF_HAS_SIFR: return &p->sifr;
	case OCF_HAS_MID_SYNC: return &p->mid_sync;
	case OCF_HAS_SIGNING: return &p->signing;
	case OCF_HAS_UNSUPPORTED: return &p->unsupported;
	default: return NULL;
	}
}

void
ocf_set(struct ocf_params *p, unsigned bit, int value)
{
	int *i = int_field(p, bit);
	bool *b = bool_field(p, bit);

	if (i != NULL) {
		*i = value;
	} else if (b != NULL) {
		*b = value != 0;
	} else {
		return;
	}
	p->has |= bit;
}

void
ocf_unset(struct ocf_params *p, unsigned bit)
{
	int *i = int_field(p, bit);
	bool *b = bool_field(p, bit);

	if (i != NULL) {
		*i = 0;
	} else if (b != NULL) {
		*b = false;
	}
	p->has &= ~bit;
}

static int
value_of(const struct ocf_params *p, unsigned bit)
{
	int *i = int_field((struct ocf_params *)p, bit);
	bool *b = bool_field((struct ocf_params *)p, bit);

	return i != NULL ? *i : b != NULL ? *b : 0;
}

void
ocf_mark(struct ocf_params *p)
{
	for (unsigned i = 0; i < sizeof(keys) / sizeof(keys[0]); i++) {
		if (value_of(p, keys[i].bit) != 0) {
			p->has |= keys[i].bit;
		}
	}
}

/*
 * The companions of 24A446, in the order CMCapture makes them. The steps are its setObject:forKeyedSubscript: calls on the
 * parent's mutable copy: "if there" where it first asks the companion for the key (a cbz), "take" where it sets the
 * companion's value as it is (nil removes the key). The keys the resolver does not read (SensorCropWidth, CropWidthForFES,
 * CaptureStillsFromVideoStream, StereoVideoAEMaxGain) are in the table too: the plug-in's own stream format keeps them.
 */
static const struct ocf_companion companions[] = {
	/* an array: one each (0x1b07b41a0) */
	{ "FESCompanionFormats", "[FESCompanionFormat]", false, false,
	  { { "FES", OCF_SET_TRUE }, { "FESWidth", OCF_TAKE }, { "FESHeight", OCF_TAKE }, { "MaxFrameRate", OCF_TAKE },
	    { "CaptureStillsFromVideoStream", OCF_SET_FALSE } } },
	/* 0x1b07b45f8 */
	{ "NonSIFRCompanionFormat", "[NonSIFRCompanionFormat]", false, false,
	  { { "SIFREnabled", OCF_SET_FALSE }, { "SIFRBinningFactor", OCF_REMOVE }, { "SensorWidth", OCF_TAKE_IF_THERE },
	    { "SensorHeight", OCF_TAKE_IF_THERE }, { "FES", OCF_TAKE }, { "FESWidth", OCF_TAKE }, { "FESHeight", OCF_TAKE },
	    { "MaxFrameRate", OCF_TAKE } } },
	/* 0x1b07b4818: the factor is NSNumber 2 (0x1ec436bc8) */
	{ "FullBinSIFRCompanionFormat", "[FullBinSIFRCompanionFormat]", false, false, { { "SIFRBinningFactor", OCF_SET_TWO } } },
	/* 0x1b07b48b0 */
	{ "MidFrameSynchronizationOptimizedCompanionFormat", "[MidFrameSynchronizationOptimizedCompanionFormat]", false, true,
	  { { "SensorWidth", OCF_TAKE_IF_THERE }, { "SensorHeight", OCF_TAKE_IF_THERE }, { "FES", OCF_TAKE_IF_THERE },
	    { "FESWidth", OCF_TAKE_IF_THERE }, { "FESHeight", OCF_TAKE_IF_THERE }, { "SIFRBinningFactor", OCF_TAKE_IF_THERE },
	    { "OptimizedForMidFrameSynchronization", OCF_SET_TRUE } } },
	/* 0x1b07b4ac0 */
	{ "ActionCameraCompanionFormat", "[ActionCameraCompanionFormat]", false, false,
	  { { "SensorWidth", OCF_TAKE_IF_THERE }, { "SensorHeight", OCF_TAKE_IF_THERE }, { "SensorCropWidth", OCF_TAKE_IF_THERE },
	    { "SensorCropHeight", OCF_TAKE_IF_THERE }, { "SIFRBinningFactor", OCF_TAKE_IF_THERE }, { "FES", OCF_REMOVE } } },
	/* 0x1b07b4c70 */
	{ "DepthCompanionFormat", "[DepthCompanionFormat]", false, false,
	  { { "FESWidth", OCF_TAKE }, { "FESHeight", OCF_TAKE }, { "FES", OCF_SET_TRUE }, { "SensorWidth", OCF_TAKE_IF_THERE },
	    { "SensorHeight", OCF_TAKE_IF_THERE }, { "SIFRBinningFactor", OCF_TAKE_IF_THERE }, { "MaxFrameRate", OCF_TAKE_IF_THERE } } },
	/* 0x1b07b4f7c: as the depth companion */
	{ "FSDNetCompanionFormat", "[FSDNetCompanionFormat]", false, false,
	  { { "FESWidth", OCF_TAKE }, { "FESHeight", OCF_TAKE }, { "FES", OCF_SET_TRUE }, { "SensorWidth", OCF_TAKE_IF_THERE },
	    { "SensorHeight", OCF_TAKE_IF_THERE }, { "SIFRBinningFactor", OCF_TAKE_IF_THERE }, { "MaxFrameRate", OCF_TAKE_IF_THERE } } },
	/* 0x1b07b5288 */
	{ "StereoVideoCompanionFormat", "[StereoVideoCompanionFormat]", false, false,
	  { { "SensorWidth", OCF_TAKE_IF_THERE }, { "SensorHeight", OCF_TAKE_IF_THERE }, { "SensorCropWidth", OCF_TAKE_IF_THERE },
	    { "SensorCropHeight", OCF_TAKE_IF_THERE }, { "SIFRBinningFactor", OCF_TAKE_IF_THERE },
	    { "StereoVideoAEMaxGain", OCF_TAKE_IF_THERE }, { "FES", OCF_REMOVE }, { "FESWidth", OCF_REMOVE }, { "FESHeight", OCF_REMOVE },
	    { "CropWidthForFES", OCF_REMOVE }, { "CropHeightForFES", OCF_REMOVE } } },
	/* 0x1b07b54b8 */
	{ "FaceIDCompanionFormat", "[FaceIDCompanionFormat]", false, false, { { "SecureSigningFaceIDSupported", OCF_SET_TRUE } } },
	/* 0x1b07b5550: a flag of the parent */
	{ "HasSensorHDRCompanionFormat", "[SensorHDRCompanionFormat]", true, false, { { "HDR", OCF_SET_TRUE } } },
};

const struct ocf_companion *
ocf_companion_rule(const char *key)
{
	for (unsigned i = 0; key != NULL && i < sizeof(companions) / sizeof(companions[0]); i++) {
		if (strcmp(companions[i].key, key) == 0) {
			return &companions[i];
		}
	}
	return NULL;
}

void
ocf_companion_params(const struct ocf_companion *c, const struct ocf_params *parent, const struct ocf_params *companion,
    struct ocf_params *out)
{
	*out = *parent;
	ocf_unset(out, OCF_HAS_UNSUPPORTED);
	for (unsigned i = 0; i < sizeof(c->steps) / sizeof(c->steps[0]) && c->steps[i].key != NULL; i++) {
		unsigned bit = ocf_key_bit(c->steps[i].key);
		bool there = companion != NULL && (companion->has & bit) != 0;

		if (bit == 0) {
			continue;               /* a key the resolver does not read */
		}
		switch (c->steps[i].op) {
		case OCF_TAKE_IF_THERE:
			if (there) {
				ocf_set(out, bit, value_of(companion, bit));
			}
			break;
		case OCF_TAKE:
			if (there) {
				ocf_set(out, bit, value_of(companion, bit));
			} else {
				ocf_unset(out, bit);
			}
			break;
		case OCF_SET_TRUE: ocf_set(out, bit, 1); break;
		case OCF_SET_FALSE: ocf_set(out, bit, 0); break;
		case OCF_REMOVE: ocf_unset(out, bit); break;
		case OCF_SET_TWO: ocf_set(out, bit, 2); break;
		}
	}
}

double
ocf_wb_gain(int fixed)
{
	return (double)fixed / 4096.0;
}

int
ocf_resolve(const struct ocf_params *p, const struct ocf_format *fs, int n)
{
	if (p->unsupported) {
		return -1;
	}
	for (int i = 0; i < n; i++) {
		if (ocf_matches(p, &fs[i])) {
			return i;
		}
	}
	return -1;
}

static void
put_le(unsigned char *at, unsigned long long v, int bytes)
{
	for (int i = 0; i < bytes; i++) {
		at[i] = (unsigned char)(v >> (8 * i));
	}
}

static long long
get_le_signed32(const unsigned char *at)
{
	unsigned long v = (unsigned long)at[0] | (unsigned long)at[1] << 8 | (unsigned long)at[2] << 16 | (unsigned long)at[3] << 24;

	return v >= 0x80000000ul ? (long long)v - 0x100000000ll : (long long)v;
}

void
ocf_isp_motion_data(unsigned char out[OCF_ISP_MOTION_SIZE], unsigned long long host_time)
{
	unsigned char *e = out + 8;

	memset(out, 0, OCF_ISP_MOTION_SIZE);
	put_le(out + 4, 1, 4);                                  /* version 0, one entry */
	put_le(e, host_time, 8);
	put_le(e + 12, (unsigned)OCF_Q30_ONE, 4);               /* quaternion w = 1, x = y = z = 0 */
	put_le(e + 32, (unsigned)-OCF_Q16_ONE, 4);              /* gravity (0, -1, 0) */
}

int
ocf_isp_motion_count(const unsigned char *data, unsigned long length)
{
	long long count;

	if (data == NULL || length < 8 || get_le_signed32(data) != 0) {
		return -1;
	}
	count = get_le_signed32(data + 4);
	if (count < 0 || (unsigned long long)length != 8ull + OCF_ISP_MOTION_ENTRY * (unsigned long long)count) {
		return -1;
	}
	return (int)count;
}

/* w x h scaled down (the same shape) to fit box_w x box_h; a box side of 0 is no limit. */
static void
fit_box(double *w, double *h, unsigned box_w, unsigned box_h)
{
	double k = 1;

	if (box_w > 0 && *w > box_w) {
		k = (double)box_w / *w;
	}
	if (box_h > 0 && *h * k > box_h) {
		k = (double)box_h / *h;
	}
	*w *= k;
	*h *= k;
}

static void
even_side(double v, unsigned *out)
{
	unsigned s = v <= 0 ? 0 : (unsigned)v & ~1u;

	*out = s < 16 ? 16 : s;
}

void
ocf_hub_asks(int fmt_w, int fmt_h, int out_w, int out_h, unsigned cam_w, unsigned cam_h, unsigned box_w, unsigned box_h,
    struct ocf_hub_asks *out)
{
	double fw = fmt_w, fh = fmt_h, pw = out_w, ph = out_h;

	if (fmt_w <= 0 || fmt_h <= 0 || fmt_w > 16384 || fmt_h > 16384) {
		fw = 1920, fh = 1080;
	}
	fit_box(&fw, &fh, box_w, box_h);
	fit_box(&fw, &fh, cam_w, cam_h);
	even_side(fw, &out->full_w);
	even_side(fh, &out->full_h);
	if (out_w <= 0 || out_h <= 0 || out_w > 16384 || out_h > 16384) {
		out->preview_w = out->full_w, out->preview_h = out->full_h;
		return;
	}
	fit_box(&pw, &ph, box_w, box_h);
	fit_box(&pw, &ph, cam_w, cam_h);
	even_side(pw, &out->preview_w);
	even_side(ph, &out->preview_h);
	if ((double)out->preview_w * out->preview_h >= (double)out->full_w * out->full_h) {
		out->preview_w = out->full_w, out->preview_h = out->full_h;
	}
}

bool
ocf_still_frame_ok(bool asks_same, bool full_selected, unsigned frames_since, unsigned frame_w, unsigned frame_h,
    unsigned preview_frame_w, unsigned preview_frame_h)
{
	if (asks_same) {
		return true;
	}
	if (!full_selected) {
		return false;
	}
	return frame_w != preview_frame_w || frame_h != preview_frame_h || frames_since >= OCF_STILL_WAIT_FRAMES;
}

double
ocf_pinhole_focal_px(double equiv35_mm, int w, int h)
{
	if (w <= 0 || h <= 0 || equiv35_mm <= 0) {
		return 0;
	}
	return equiv35_mm / 43.27 * sqrt((double)w * w + (double)h * h);
}

double
ocf_lens_fov_deg(double wide_fov_deg, double lens_of_wide)
{
	const double pi = 3.14159265358979323846;

	if (!(wide_fov_deg > 0) || wide_fov_deg >= 180) {
		return 0;
	}
	if (!(lens_of_wide > 0) || lens_of_wide > 100 || lens_of_wide == 1) {
		return wide_fov_deg;
	}
	return 2 * atan(tan(wide_fov_deg / 2 * pi / 180) / lens_of_wide) * 180 / pi;
}

int
ocf_frame_quadra_binning(bool quadra_tuning)
{
	return quadra_tuning ? 1 : 0;
}

bool
ocf_crop_turns(int out_w, int out_h, int crop_w, int crop_h, int space_w, int space_h)
{
	if (out_w <= 0 || out_h <= 0 || crop_w <= 0 || crop_h <= 0 || out_w == out_h || crop_w == crop_h) {
		return false;
	}
	if ((out_w > out_h) == (crop_w > crop_h)) {
		return false;
	}
	return space_w <= 0 || space_h <= 0 || (crop_h <= space_w && crop_w <= space_h);
}

bool
ocf_crop_squares(int out_w, int out_h, int crop_w, int crop_h, int space_w, int space_h)
{
	int side = crop_w > crop_h ? crop_w : crop_h;

	if (out_w <= 0 || out_w != out_h || crop_w <= 0 || crop_h <= 0 || crop_w == crop_h) {
		return false;
	}
	return space_w <= 0 || space_h <= 0 || (side <= space_w && side <= space_h);
}

bool
ocf_output_region(int buf_w, int buf_h, int cfg_w, int cfg_h, int *w, int *h)
{
	bool in = buf_w > 0 && buf_w == buf_h && cfg_w > 0 && cfg_h > 0 && cfg_w != cfg_h && cfg_w <= buf_w &&
	    cfg_h <= buf_h;

	*w = in ? cfg_w & ~1 : buf_w;
	*h = in ? cfg_h & ~1 : buf_h;
	return in;
}

bool
ocf_output_fill(bool region_on, int buf_w, int buf_h, int cfg_w, int cfg_h, int *w, int *h)
{
	if (!region_on || cfg_w <= 0) {
		*w = buf_w, *h = buf_h;
		return false;
	}
	return ocf_output_region(buf_w, buf_h, cfg_w, cfg_h, w, h);
}

bool
ocf_fes_crop_opens(int native_w, int native_h, int crop_w, int crop_h)
{
	return native_w > 0 && native_w == native_h && crop_w > 0 && crop_h > 0 && crop_w != crop_h &&
	    crop_w <= native_w && crop_h <= native_h;
}

double
ocf_lens_place(double field, double of_wide)
{
	double k;

	if (!(field > 0) || !(of_wide > 0)) {
		return 1;
	}
	k = field / of_wide;
	return k < OCF_LENS_PLACE_SLACK && k > 1 / OCF_LENS_PLACE_SLACK ? 1 : k;
}

/* the slot of the camera FOCAL_UM (a new one taken), OCF_SENSORS: none left */
static unsigned
sensor_slot(const struct ocf_sensors *t, uint32_t focal_um)
{
	unsigned i;

	for (i = 0; i < OCF_SENSORS && t->focal_um[i] != 0 && t->focal_um[i] != focal_um; i++) {
	}
	return i;
}

void
ocf_sensor_seen(struct ocf_sensors *t, uint32_t focal_um, double field)
{
	unsigned i;
	bool cut = focal_um != 0 && t->last_focal_um != 0 && focal_um != t->last_focal_um && field > 0 &&
	    field >= t->last_field * 0.999;

	t->last_focal_um = focal_um;
	t->last_field = field;
	if (focal_um == 0 || !(field > 0)) {
		t->run = 0;
		return;
	}
	if (cut && (i = sensor_slot(t, focal_um)) < OCF_SENSORS && t->focal_um[i] != 0 && field < t->base[i]) {
		t->base[i] = field;     /* the camera the HAL changed to gives this field: a steadier, narrower one was not its widest */
	}
	if (focal_um != t->run_focal_um || field != t->run_field) {
		t->run_focal_um = focal_um;
		t->run_field = field;
		t->run = 1;
		return;
	}
	if (++t->run < OCF_SENSOR_STEADY) {
		return;
	}
	t->run = OCF_SENSOR_STEADY;
	i = sensor_slot(t, focal_um);
	if (i == OCF_SENSORS) {
		return;
	}
	if (t->focal_um[i] == 0 || field < t->base[i]) {
		t->focal_um[i] = focal_um;
		t->base[i] = field;
	}
}

double
ocf_sensor_field(const struct ocf_sensors *t, uint32_t focal_um, double field)
{
	for (unsigned i = 0; focal_um != 0 && field > 0 && i < OCF_SENSORS && t->focal_um[i] != 0; i++) {
		if (t->focal_um[i] == focal_um) {
			return t->base[i] > field ? t->base[i] : field;
		}
	}
	return field;
}

double
ocf_zoom_field(struct ocf_zoom_track *t, double shown, double asked, double target, uint32_t camera, bool *at_limit)
{
	*at_limit = false;
	if (!(shown > 0) || !(asked > 0) || !(target > 0)) {
		return target;
	}
	if (!(t->asked > 0) || fabs(asked - t->asked) > t->asked * 0.001) {
		t->at_ask = t->last > 0 ? t->last : shown;
		t->camera_at_ask = t->camera != 0 ? t->camera : camera;
		t->asked = asked;
		t->same = 0;            /* the frames before the ask say nothing of how the HAL takes it */
	}
	if (t->lo > 0 && shown < t->lo * 0.998) {
		t->lo = 0;
	}
	if (t->hi > 0 && shown > t->hi * 1.002) {
		t->hi = 0;
	}
	if (t->last > 0 && fabs(shown - t->last) <= t->last * 0.001) {
		t->same++;
	} else {
		t->same = 1;
		t->last = shown;
	}
	t->camera = camera;
	if (fabs(shown - asked) > asked * 0.005) {
		bool moved = fabs(shown - t->at_ask) > t->at_ask * 0.005 || (camera != 0 && camera != t->camera_at_ask);

		if ((moved && t->same >= OCF_ZOOM_LIMIT_FRAMES) || t->same >= OCF_ZOOM_LIMIT_STEADY) {
			if (asked < shown && (!(t->lo > 0) || shown < t->lo)) {
				t->lo = shown;
			}
			if (asked > shown && shown > t->hi) {
				t->hi = shown;
			}
		}
	}
	if (t->lo > 0 && asked < t->lo && shown <= t->lo * 1.002) {
		*at_limit = true;
		return target;
	}
	/* at the upper end the picture is what the frame says, the rest cropped from it (camera-lens28, zm144: the lens
	 * guard's 2.90x on the wide for 4.30x and 9.01x, taken for the field asked, was shown uncropped at both) */
	*at_limit = t->hi > 0 && asked > t->hi && shown >= t->hi * 0.998;
	return target * shown / asked;
}

static double
ocf_ease(uint64_t since_ns, uint64_t over_ns)
{
	double e = since_ns >= over_ns ? 1.0 : (double)since_ns / (double)over_ns;

	return e * e * (3 - 2 * e);
}

double
ocf_hold_step(struct ocf_hold *h, double k, double z, uint64_t now_ns)
{
	double target = 1;

	if (!(h->m >= 1)) {
		h->m = 1;
	}
	z = z > 1 ? z : 1;
	if (k > z * 1.005) {
		if (h->held_from_ns == 0) {
			h->held_from_ns = now_ns != 0 ? now_ns : 1;
		}
		if (now_ns - h->held_from_ns < OCF_HOLD_MAX_NS) {
			target = k / z * OCF_HOLD_OVERSCAN;
		}
	} else {
		h->held_from_ns = 0;
	}
	if (target >= h->m * 0.999 || h->m < 1.02) {
		h->m = target;
		h->anim = false;
		return h->m;
	}
	if (!h->anim) {
		h->anim = true;
		h->from = h->m;
		h->anim_from_ns = now_ns;
	}
	if (now_ns - h->anim_from_ns >= OCF_HOLD_ANIM_NS) {
		h->anim = false;
		h->m = target;
	} else {
		h->m = target * pow(h->from / target, 1 - ocf_ease(now_ns - h->anim_from_ns, OCF_HOLD_ANIM_NS));
	}
	return h->m;
}

double
ocf_zoom_ease_step(struct ocf_zoom_ease *e, double asked, double floor, uint64_t now_ns, bool *forced)
{
	const double c = log(OCF_EASE_STEP), a = c / OCF_EASE_ACCEL_FRAMES;
	double goal, d, lf, before, step, da;

	*forced = false;
	if (!(asked > 0)) {
		asked = floor > 0 ? floor : 1;
	}
	goal = log(floor > asked ? floor : asked);
	/* iOS's own step this frame (camera-lens30): a ramp's, not a jump. camera-lens33 took a step over a time with no
	 * frame as that many frames' steps: zm150's 1x -> 4x followed iOS's first step of 1.74 at the master change
	 * (camera-lens34: a jump again, eased) */
	da = e->own && !e->capped && e->asked_on ? log(asked) - e->asked : 0;
	step = fabs(da);
	/* past a ramp's step: a jump, unless iOS's ramp moved that way just before (a skip of it: camera-lens40, zm157) */
	if (step > log(OCF_EASE_FOLLOW_MAX) && !(e->skip && e->ramp_dir != 0 && (da < 0 ? -1 : 1) == e->ramp_dir &&
	                                         now_ns - e->ramp_ns < OCF_EASE_RAMP_NS)) {
		step = 0;
	}
	e->asked = log(asked), e->asked_on = e->own;
	if (!e->on || now_ns - e->last_ns >= OCF_EASE_RESET_NS) {
		e->on = true;
		e->x = goal, e->v = 0;
		e->last_ns = now_ns;
		return exp(goal);
	}
	const uint64_t dt = now_ns - e->last_ns;

	e->last_ns = now_ns;
	before = e->x;
	d = goal - e->x;
	if (floor > 0 && floor > asked * 1.005) {
		e->held_ns = now_ns;    /* held by the HAL's picture (camera-lens44) */
	}
	if (e->end_ease) {
		/* camera-zoom2: the floor let go of what was shown more than 2% above what iOS asks */
		bool held = floor > 0 && floor > asked * 1.005;

		if (e->was_held && !held && d < -log(1.02)) {
			e->release_ns = now_ns;
			e->release_d = -d;
		}
		e->was_held = held;
	}
	if (step * OCF_EASE_FOLLOW > c) {
		/* iOS ramps: follow it, at most a tenth faster than it moves (camera-lens30); a skip of its ramp at most a
		 * tenth faster than the mean of it and the ramp's step before (camera-lens40) */
		int dir = da < 0 ? -1 : 1;
		bool skip = e->skip && e->ramp_dir == dir && now_ns - e->ramp_ns < OCF_EASE_RAMP_NS && e->ramp_step > 0 &&
		    step > OCF_EASE_SKIP * e->ramp_step && step > log(OCF_EASE_SKIP_MIN);
		double cap = (skip ? (e->ramp_step + step) / 2 : step) * OCF_EASE_FOLLOW;

		double v = fabs(d) <= cap ? d : d < 0 ? -cap : cap;

		e->ramp_step = skip ? e->ramp_step : step;
		e->ramp_dir = dir, e->ramp_ns = now_ns;
		if (e->glide && e->held_ns != 0 && now_ns - e->held_ns < OCF_GLIDE_ACCEL_NS && fabs(v) > fabs(e->v)) {
			/* after a hold: from rest, faster by at most A a frame (camera-lens44) */
			v = v < 0 ? fmax(v, fmin(e->v, 0) - a) : fmin(v, fmax(e->v, 0) + a);
		}
		e->v = v;
		e->x += e->v;
	} else {
		/* iOS stands still: never faster than the ease (a speed of iOS's ramp is not carried on) */
		e->v = fmax(fmin(e->v, c), -c);
		if (fabs(d) <= a && fabs(e->v) <= a) {
			e->x = goal, e->v = 0;
		} else {
			/* the fastest speed that still stops at the goal, slowing by a a frame: v (v / a + 1) / 2 <= |d| */
			double stop = (sqrt(1 + 8 * fabs(d) / a) - 1) * a / 2, want = d < 0 ? -fmin(stop, c) : fmin(stop, c), x;

			e->v = want < e->v - a ? e->v - a : want > e->v + a ? e->v + a : want;
			x = e->x + e->v;
			/* past the goal (it came nearer): stop there */
			e->x = (e->v > 0 && x > goal) || (e->v < 0 && x < goal) ? goal : x;
			if (e->x == goal) {
				e->v = 0;
			}
		}
	}
	if (e->end_ease && e->release_ns != 0 && now_ns - e->release_ns < OCF_HOLD_END_NS && e->x < before) {
		/* camera-zoom2: down from the hold's end no faster than iOS's own step down and the gap's share of the time */
		double extra = e->release_d * (double)(dt < OCF_HOLD_END_NS ? dt : OCF_HOLD_END_NS) / (double)OCF_HOLD_END_NS;
		double low = before + (da < 0 ? da : 0) - extra;

		if (e->x < low) {
			e->x = low > goal ? low : goal;
			e->v = e->x - before;
		}
	}
	if (floor > 0 && e->x < (lf = log(floor))) {
		*forced = lf - before > c * 1.0001;
		e->v = fmax(fmin(lf - e->x, c), 0);
		e->x = lf;
	}
	return exp(e->x);
}

static int64_t
i64_abs(int64_t v)
{
	return v < 0 ? -v : v;
}

/* the entry I places back from the newest (0: the newest) */
static unsigned
ios_ramp_slot(const struct ocf_ios_ramp *r, unsigned i)
{
	return (r->next + OCF_IOS_RAMP_N - 1 - i) % OCF_IOS_RAMP_N;
}

/* the time between iOS's last two frames (a frame at 30 fps when fewer are known, or they make no sense) */
static int64_t
ios_ramp_period(const struct ocf_ios_ramp *r)
{
	int64_t d = r->n >= 2 ? r->pts_ns[ios_ramp_slot(r, 0)] - r->pts_ns[ios_ramp_slot(r, 1)] : 0;

	return d >= 4000000 && d <= 200000000 ? d : 33333333;
}

void
ocf_ios_ramp_frame(struct ocf_ios_ramp *r, int64_t pts_ns, double zoom)
{
	if (!(zoom > 0)) {
		return;
	}
	/* the same frame time said again (both of iOS's per-frame calls, or a frame computed twice): its last zoom */
	if (r->n != 0 && i64_abs(r->pts_ns[ios_ramp_slot(r, 0)] - pts_ns) < 1000000) {
		r->zoom[ios_ramp_slot(r, 0)] = zoom;
		return;
	}
	r->pts_ns[r->next] = pts_ns;
	r->zoom[r->next] = zoom;
	r->next = (r->next + 1) % OCF_IOS_RAMP_N;
	r->n += r->n < OCF_IOS_RAMP_N;
}

/* the entry nearest PTS_NS within 40% of a frame: its zoom and time */
static bool
ios_ramp_near(const struct ocf_ios_ramp *r, int64_t pts_ns, double *zoom, int64_t *at)
{
	int64_t tol = ios_ramp_period(r) * 2 / 5, best = INT64_MAX;

	for (unsigned i = 0; i < r->n; i++) {
		unsigned s = ios_ramp_slot(r, i);
		int64_t d = i64_abs(r->pts_ns[s] - pts_ns);

		if (d <= tol && d < best) {
			best = d;
			*zoom = r->zoom[s];
			*at = r->pts_ns[s];
		}
		if (r->pts_ns[s] < pts_ns - tol) {
			break;      /* older ones are further */
		}
	}
	return best != INT64_MAX;
}

bool
ocf_ios_ramp_at(const struct ocf_ios_ramp *r, int64_t pts_ns, double *zoom)
{
	int64_t at;

	return ios_ramp_near(r, pts_ns, zoom, &at);
}

unsigned
ocf_ios_ramp_ahead(const struct ocf_ios_ramp *r, int64_t pts_ns)
{
	int64_t period = ios_ramp_period(r), d;

	if (r->n == 0) {
		return 0;
	}
	d = pts_ns - r->pts_ns[ios_ramp_slot(r, 0)];
	if (d <= period * 2 / 5) {
		return 0;
	}
	d = (d + period / 2) / period;
	return d < 1 ? 1 : d > 8 ? 8 : (unsigned)d;
}

/* two zooms iOS said equal (its repeated crop of a frame; camera-zoom2) */
static bool
ocf_same_zoom(double a, double b)
{
	return a > 0 && b > 0 && fabs(a / b - 1) < 1e-4;
}

double
ocf_ios_ramp_extrapolate(const struct ocf_ios_ramp *r, unsigned frames, double target)
{
	double last, prev, z;

	if (r->n == 0) {
		return target;
	}
	last = r->zoom[ios_ramp_slot(r, 0)];
	prev = r->n >= 2 ? r->zoom[ios_ramp_slot(r, 1)] : last;
	/* camera-zoom2/zoom3: iOS's crop in steps of L frames (perf2's story D: 3.05, 2.99, 2.99, 2.92, 2.92, 2.86 a frame, L 2;
	 * ig5's story 2: a 2.4% step every third frame for 9 s, L 3): the last step carried on every frame placed the frames
	 * between the steps a step ahead of iOS, the screen in and out by a step. Seen in the ring (the run of the last zoom,
	 * r frames, after a whole run of L of 2-4 frames, each a step the same way, toward the target), a frame AHEAD steps
	 * on the runs' beat: the first step after L - r more frames, then one every L. */
	if (r->n >= 4 && target > 0) {
		unsigned run = 1, len = 0, i;
		double before, older;

		while (run < r->n && run <= OCF_IOS_STAIR_MAX && ocf_same_zoom(r->zoom[ios_ramp_slot(r, run)], last)) {
			run++;
		}
		if (run < r->n) {
			before = r->zoom[ios_ramp_slot(r, run)];
			for (i = run; i < r->n && len <= OCF_IOS_STAIR_MAX && ocf_same_zoom(r->zoom[ios_ramp_slot(r, i)], before); i++) {
				len++;
			}
			if (len >= 2 && len <= OCF_IOS_STAIR_MAX && run <= len && (i < r->n || run >= 2)) {
				/* the run before: a step the same way (none kept, the ring's first run: only once the last zoom came twice) */
				older = i < r->n ? r->zoom[ios_ramp_slot(r, i)] : before / (last / before);
				if (!ocf_same_zoom(last, before) && (last - before) * (before - older) > 0 &&
				    (last - before) * (target - last) > 0) {
					double s = last / before;
					unsigned steps = frames + run > len ? 1 + (frames + run - len - 1) / len : 0;

					z = last * pow(s, steps);
					return (target > last && z > target) || (target < last && z < target) ? target : z;
				}
			}
		}
	}
	if (!(target > 0) || last == target || prev == last || (last - prev) * (target - last) <= 0) {
		/* at rest, or not moving toward the target: the last zoom said (a jump comes as one) */
		return last;
	}
	z = last * pow(last / prev, frames);
	return (target > last && z > target) || (target < last && z < target) ? target : z;
}

double
ocf_shown_field(double field, double out, double crop)
{
	if (!(field > 0) || !(out > 0)) {
		return 0;
	}
	return field / out * (crop > 1 ? crop : 1);
}

bool
ocf_ios_ramp_back(const struct ocf_ios_ramp *r, unsigned back, double *zoom)
{
	if (back >= r->n) {
		return false;
	}
	*zoom = r->zoom[ios_ramp_slot(r, back)];
	return true;
}

int
ocf_ios_delay_match(const struct ocf_ios_ramp *model, double applied)
{
	int found = -1;
	double best = 1, second = 1;

	if (!(applied > 0)) {
		return -1;
	}
	/* the nearest entry of the last OCF_IOS_DELAY_MAX + 1, within 1.5% and clearly nearer than any other (camera-lens27:
	 * zm142-zm143's ramps matched none within 0.1% for frames on end, iOS's crop a little off its model's, and the
	 * delay kept from before was a frame off: placed for 1.88 where iOS cropped 1.66, black at 0.5x; 4.67 for 7.92) */
	for (unsigned i = 0; i <= OCF_IOS_DELAY_MAX && i < model->n; i++) {
		double e = fabs(model->zoom[ios_ramp_slot(model, i)] - applied) / applied;

		if (e < best) {
			second = best, best = e, found = (int)i;
		} else if (e < second) {
			second = e;
		}
	}
	if (found < 0 || best > 0.015 || second < fmax(2 * best, 0.005)) {
		return -1;      /* none near, or several (a zoom at rest says nothing) */
	}
	/* and where the model changed: the entry before it another zoom (a lone entry, or the oldest kept, says nothing) */
	if ((unsigned)found + 1 >= model->n ||
	    fabs(model->zoom[ios_ramp_slot(model, (unsigned)found + 1)] - applied) <= applied * 0.005) {
		return -1;
	}
	return found;
}

int
ocf_ios_ramp_way(const struct ocf_ios_ramp *model, int found)
{
	double at, before;

	if (found < 0 || !ocf_ios_ramp_back(model, (unsigned)found, &at) ||
	    !ocf_ios_ramp_back(model, (unsigned)found + 1, &before) || !(at > 0) || !(before > 0) ||
	    fabs(at - before) <= at * 0.002) {
		return -1;
	}
	return at < before ? 1 : 0;
}

int
ocf_ios_delay_way_of(double target, double now)
{
	return !(target > 0) || !(now > 0) ? -1 : target < now * 0.995 ? 1 : target > now * 1.005 ? 0 : -1;
}

int
ocf_ios_delay_for(int last, const int way[2], double target, double now)
{
	int w = ocf_ios_delay_way_of(target, now);

	return w >= 0 && way[w] >= 0 ? way[w] : last;
}

/* the band of ZOOM in ocf_ios_delay_map (-1: none) */
static int
ios_delay_band(double zoom)
{
	double b;

	if (!(zoom > 0)) {
		return -1;
	}
	b = floor(log2(zoom / OCF_IOS_DELAY_ZOOM_MIN) * OCF_IOS_DELAY_PER_OCTAVE);
	return b < 0 ? 0 : b >= OCF_IOS_DELAY_BANDS ? (int)OCF_IOS_DELAY_BANDS - 1 : (int)b;
}

void
ocf_ios_delay_map_note(struct ocf_ios_delay_map *m, int way, double zoom, int delay)
{
	int b = ios_delay_band(zoom);

	if (m != NULL && (way == 0 || way == 1) && b >= 0 && delay >= 0 && delay < 255) {
		m->d[way][b] = (uint8_t)(delay + 1);
	}
}

int
ocf_ios_delay_map_at(const struct ocf_ios_delay_map *m, int way, double zoom, int last)
{
	int b = ios_delay_band(zoom);

	if (m == NULL || (way != 0 && way != 1) || b < 0) {
		return last;
	}
	/* that band's, else the nearest learned (the lower of two as near: the zoom a frame on, a zoom out's) */
	for (int i = 0; i < (int)OCF_IOS_DELAY_BANDS; i++) {
		if (b - i >= 0 && m->d[way][b - i] != 0) {
			return m->d[way][b - i] - 1;
		}
		if (b + i < (int)OCF_IOS_DELAY_BANDS && m->d[way][b + i] != 0) {
			return m->d[way][b + i] - 1;
		}
	}
	return last;
}

void
ocf_ios_delay_map_text(const struct ocf_ios_delay_map *m, int way, char *buf, size_t size)
{
	size_t used = 0;

	if (size == 0) {
		return;
	}
	buf[0] = 0;
	for (int i = 0; m != NULL && (way == 0 || way == 1) && i < (int)OCF_IOS_DELAY_BANDS; i++) {
		int b = way == 1 ? (int)OCF_IOS_DELAY_BANDS - 1 - i : i, e = b, n;
		double lo, hi;

		if (m->d[way][b] == 0) {
			continue;
		}
		/* the run of learned bands of the same delay (unlearned ones between them included) */
		for (int j = way == 1 ? b - 1 : b + 1; j >= 0 && j < (int)OCF_IOS_DELAY_BANDS; j += way == 1 ? -1 : 1) {
			if (m->d[way][j] != 0 && m->d[way][j] != m->d[way][b]) {
				break;
			}
			if (m->d[way][j] != 0) {
				e = j;
			}
		}
		lo = OCF_IOS_DELAY_ZOOM_MIN * exp2((double)(b < e ? b : e) / OCF_IOS_DELAY_PER_OCTAVE);
		hi = OCF_IOS_DELAY_ZOOM_MIN * exp2((double)((b > e ? b : e) + 1) / OCF_IOS_DELAY_PER_OCTAVE);
		n = snprintf(buf + used, size - used, "%s%.2f-%.2f %d", used != 0 ? ", " : "", way == 1 ? hi : lo,
		    way == 1 ? lo : hi, m->d[way][b] - 1);
		if (n < 0 || (size_t)n >= size - used) {
			break;
		}
		used += (size_t)n;
		i += way == 1 ? b - e : e - b;
	}
	if (used == 0) {
		snprintf(buf, size, "none");
	}
}

double
ocf_ios_zoom_floor(double zoom, double target, unsigned frames)
{
	if (!(zoom > 0) || !(target > 0) || target >= zoom || frames == 0) {
		return zoom;
	}
	return target + (zoom - target) * pow(OCF_IOS_GUESS_SHARE, frames > 16 ? 16 : frames);
}

void
ocf_ios_zoom_guess(const struct ocf_ios_ramp *said, const struct ocf_ios_ramp *model, bool delayed, int delay,
    int64_t pts_ns, double target, struct ocf_ios_guess *g)
{
	ocf_ios_zoom_guess_drops(said, model, delayed, delay, pts_ns, target, NULL, g);
}

void
ocf_ios_drop_note(struct ocf_ios_drops *d, int64_t pts_ns)
{
	if (pts_ns != 0) {
		d->pts_ns[d->next++ % OCF_IOS_DROPS_N] = pts_ns;
	}
}

unsigned
ocf_ios_drops_between(const struct ocf_ios_drops *d, int64_t after_ns, int64_t before_ns)
{
	unsigned n = 0;

	for (unsigned i = 0; d != NULL && i < OCF_IOS_DROPS_N; i++) {
		n += d->pts_ns[i] != 0 && d->pts_ns[i] > after_ns && d->pts_ns[i] < before_ns;
	}
	return n;
}

void
ocf_ios_zoom_guess_drops(const struct ocf_ios_ramp *said, const struct ocf_ios_ramp *model, bool delayed, int delay,
    int64_t pts_ns, double target, const struct ocf_ios_drops *drops, struct ocf_ios_guess *g)
{
	ocf_ios_zoom_guess_sent(said, model, delayed, delay, pts_ns, target, NULL, drops, g);
}

bool
ocf_ios_sent_ahead(const struct ocf_ios_drops *sent, int64_t newest_ns, int64_t pts_ns, unsigned *ahead)
{
	bool covers = false;

	for (unsigned i = 0; sent != NULL && i < OCF_IOS_DROPS_N; i++) {
		covers = covers || (sent->pts_ns[i] != 0 && sent->pts_ns[i] <= newest_ns + 1000000);
	}
	if (!covers || pts_ns <= newest_ns) {
		return false;
	}
	/* the frames given since the last said (within 1 ms of its time: that frame) and this one */
	*ahead = 1 + ocf_ios_drops_between(sent, newest_ns + 1000000, pts_ns - 1000000);
	*ahead = *ahead > 8 ? 8 : *ahead;
	return true;
}

static void ios_zoom_guess_core(const struct ocf_ios_ramp *said, const struct ocf_ios_ramp *model, bool delayed,
    const struct ocf_ios_delay_map *map, int delay, int64_t pts_ns, double target, const struct ocf_ios_drops *sent,
    const struct ocf_ios_drops *drops, struct ocf_ios_guess *g);

void
ocf_ios_zoom_guess_sent(const struct ocf_ios_ramp *said, const struct ocf_ios_ramp *model, bool delayed, int delay,
    int64_t pts_ns, double target, const struct ocf_ios_drops *sent, const struct ocf_ios_drops *drops,
    struct ocf_ios_guess *g)
{
	ios_zoom_guess_core(said, model, delayed, NULL, delay, pts_ns, target, sent, drops, g);
}

bool
ocf_ios_delayed_now(uint64_t delayed_ns, uint64_t plain_ns)
{
	return delayed_ns != 0 && !(plain_ns > delayed_ns && plain_ns - delayed_ns >= OCF_IOS_DELAYED_GONE_NS);
}

void
ocf_ios_zoom_guess_map(const struct ocf_ios_ramp *said, const struct ocf_ios_ramp *model, bool delayed,
    const struct ocf_ios_delay_map *map, int delay, int64_t pts_ns, double target, const struct ocf_ios_drops *sent,
    const struct ocf_ios_drops *drops, struct ocf_ios_guess *g)
{
	ios_zoom_guess_core(said, model, delayed, map, delay, pts_ns, target, sent, drops, g);
}

static void
ios_zoom_guess_core(const struct ocf_ios_ramp *said, const struct ocf_ios_ramp *model, bool delayed,
    const struct ocf_ios_delay_map *map, int delay, int64_t pts_ns, double target, const struct ocf_ios_drops *sent,
    const struct ocf_ios_drops *drops, struct ocf_ios_guess *g)
{
	unsigned ahead, dropped, given;
	double z;
	int64_t at;
	bool other = false;

	memset(g, 0, sizeof(*g));
	if (ios_ramp_near(said, pts_ns, &z, &at)) {
		/* another frame's (camera-lens46, zm163): iOS says each frame's own time, so an entry within 1 ms of another
		 * frame given to iOS is that one's. The 40% of a frame is of the last two said, a gap's 57-65 ms at a lens's
		 * first frames: the ultra-wide's 2 frames 14 and 26 ms apart took the frame before's crop as said, placed for
		 * 1.17 where iOS cropped 1.10 and 2.47 where 1.92 (the screen 29% wider, then back 20%) */
		other = sent != NULL && i64_abs(at - pts_ns) >= 1000000 &&
		    ocf_ios_drops_between(sent, at - 1000000, at + 1000000) != 0;
		if (!other) {
			g->zoom = g->lo = g->rest = z;
			g->how = OCF_IOS_SAID;
			return;
		}
	}
	ahead = other ? 1 : ocf_ios_ramp_ahead(said, pts_ns);
	if (ahead == 0) {
		return;         /* nothing said: the stream selector's zoom stands */
	}
	/* the frames iOS never got are no steps of its ramp (camera-lens29, zm145): counted at the frames' own period (the
	 * last two said, less the drops between them) and taken off */
	if (drops != NULL) {
		int64_t newest = said->pts_ns[ios_ramp_slot(said, 0)], period = 33333333, d = pts_ns - newest;

		if (said->n >= 2) {
			int64_t older = said->pts_ns[ios_ramp_slot(said, 1)];

			period = (newest - older) / (1 + (int64_t)ocf_ios_drops_between(drops, older, newest));
			period = period >= 4000000 && period <= 200000000 ? period : 33333333;
		}
		dropped = ocf_ios_drops_between(drops, newest, pts_ns);
		ahead = (unsigned)((d + period / 2) / period);
		ahead = ahead > dropped ? ahead - dropped : 1;
		ahead = ahead > 8 ? 8 : ahead;
	}
	/* the frames given to iOS, counted (camera-lens31, zm146): a gap with no frame at all (the HAL's 56 ms at a master
	 * change) is no step of iOS's ramp either */
	if (ocf_ios_sent_ahead(sent, said->pts_ns[ios_ramp_slot(said, 0)], pts_ns, &given)) {
		ahead = given;
	}
	g->how = OCF_IOS_GUESS;
	/* camera-lens47: the delay of the frame's own zoom, the model's carried on AHEAD frames (iOS sets it from the zoom
	 * of the frame it crops) */
	if (map != NULL && delayed && model->n != 0) {
		double now = 0;

		(void)ocf_ios_ramp_back(said, 0, &now);
		delay = ocf_ios_delay_map_at(map, ocf_ios_delay_way_of(target, now), ocf_ios_ramp_extrapolate(model, ahead,
		    target), delay);
	}
	/* the model only while it is fed with the crops: zm149's video at 4x, iOS's handler called without the applied
	 * zoom (updateZoomModelForNextFrameWithPTS:captureID: alone), the model's last the photo mode's 2.00 where iOS
	 * cropped 7.9: the guarded wide's 2.90x shrunk to a quarter on black for 2 s (camera-lens33) */
	if (delayed && delay >= 0 && model->n != 0 &&
	    model->pts_ns[ios_ramp_slot(model, 0)] + 1000000 >= said->pts_ns[ios_ramp_slot(said, 0)]) {
		/* the crop of the frame AHEAD past the last said is the model's of DELAY frames before it (a model ring too
		 * short for it: the handler asked one frame past its newest) */
		unsigned d = (unsigned)delay;

		if (ahead <= d && ocf_ios_ramp_back(model, d - ahead, &z)) {
			double newer;

			g->zoom = g->rest = z;
			g->how = OCF_IOS_KNOWN;
			/* its bound: the crop of a delay a frame shorter, the model's next zoom (camera-lens27, zm143's second
			 * 1x -> 0.5x: the delay kept a frame long, the wide placed for 1.88 where iOS cropped 1.66, black at 84-97%
			 * of the width for 4 frames; with the bound at or under 1 the wide fills the buffer) */
			if (d - ahead == 0 || !ocf_ios_ramp_back(model, d - ahead - 1, &newer)) {
				newer = ocf_ios_ramp_extrapolate(model, 1, target);
			}
			g->lo = fmin(z, newer);
			return;
		}
		g->predict = ahead > d ? ahead - d : 1;
		/* bounded whatever the delay (camera-lens38): with 0 too. zm155: the delay learned 0 at the last ramp's end
		 * (its crops at the target with the model), 2 again 3 frames into the next; its first frames unbounded, the
		 * handler's 4.02 placed where iOS cropped 7.92 (8x -> 1x), 6.55 where 13.93 (8x -> 0.5x), 4.23 where 7.03
		 * (4x -> 0.5x): 1.25-1.72 tighter. camera-lens34 to 36 bounded only with a delay of 1 or more */
		g->bounded = true;
		g->undelayed = d == 0;
		(void)ocf_ios_ramp_back(said, 0, &g->said);
		g->ahead = ahead;
		for (unsigned i = 0; i < 3; i++) {
			double newer, older;

			if (ocf_ios_ramp_back(said, i, &newer) && ocf_ios_ramp_back(said, i + 1, &older) && newer > 0 && older > 0) {
				g->said_step = fmax(g->said_step, fabs(log(newer / older)));
			}
		}

		for (unsigned i = 0; i < 3; i++) {
			double newer, older;

			if (ocf_ios_ramp_back(model, i, &newer) && ocf_ios_ramp_back(model, i + 1, &older) && newer > 0 && older > 0) {
				g->step = fmax(g->step, fabs(log(newer / older)));
			}
		}
		(void)ocf_ios_ramp_back(model, 0, &g->rest);
		g->zoom = ocf_ios_ramp_extrapolate(model, g->predict, target);
		g->lo = ocf_ios_zoom_floor(g->zoom, target, g->predict);
		return;
	}
	(void)ocf_ios_ramp_back(said, 0, &g->rest);
	g->zoom = ocf_ios_ramp_extrapolate(said, ahead, target);
	g->lo = ocf_ios_zoom_floor(g->zoom, target, ahead);
	/* the handler's prediction is of its model: the crop's own when there is no delay between them */
	g->predict = delayed ? 0 : ahead;
}

void
ocf_ios_zoom_predicted(struct ocf_ios_guess *g, double predicted, double target)
{
	if (g->predict == 0 || g->how != OCF_IOS_GUESS || predicted < 0) {
		return;         /* not asked, or no handler: the last steps carried on */
	}
	if (predicted > 0) {
		/* with iOS's delay (G->bounded), kept near the model's last zoom (G->rest): each frame predicted at most
		 * OCF_IOS_PREDICT_FOLLOW times the largest of the model's last 3 steps (G->step) and OCF_IOS_PREDICT_SLACK more
		 * (a ramp starts from rest: iOS's first step 5%, zm141 and zm147). zm147's zoom outs from 8x and 4x: the
		 * handler 2-3 frames ahead of iOS's crop at a ramp's start (8x -> 1x: 4.02 where iOS cropped 8.59, the picture
		 * 1.61 times tighter, then 0.45 back; camera-lens32). Its prediction stays the lower bound (no black down to it),
		 * itself at most the bound again under the crop placed for (camera-lens33, zm148's 4x -> 0.5x: the handler's
		 * 3.65 where iOS cropped 7.03 covered, the picture 1.45 times tighter) */
		double z = predicted, lo = predicted;

		g->handler = predicted;
		if (g->bounded && g->rest > 0) {
			/* G->strict (camera-lens34, zm150): one of the model's steps whatever the frames predicted; camera-lens33's
			 * 2 times its steps a frame predicted let 4.02 through where iOS cropped 7.92 in the guarded 8x -> 1x (its
			 * model 2 frames into the ramp already). Not strict (the HAL's picture no wider than the crop: zm141's 5x):
			 * camera-lens33's, a crop placed too large there is black around */
			double b = g->strict ? (g->undelayed ? (g->predict > 8 ? 8 : g->predict) : 1) * (g->step +
			    log(OCF_IOS_PREDICT_SLACK)) :
			    (g->predict > 8 ? 8 : g->predict) * (OCF_IOS_PREDICT_FOLLOW * g->step + log(OCF_IOS_PREDICT_SLACK));
			z = z < g->rest * exp(-b) ? g->rest * exp(-b) : z > g->rest * exp(b) ? g->rest * exp(b) : z;
			/* strict, a zoom out: never more than one of iOS's own steps under its last said crop (camera-lens36, zm153's
			 * 4x -> 0.5x and 4x -> 1x: a frame after a 60-70 ms gap placed for 4.23 where iOS cropped 7.03, 2.41 where
			 * 4.04, the model's own last zoom itself ahead of iOS's crop: 1.25 tighter) */
			if (g->strict && g->steady && g->said > 0 && z < g->said &&
			    (g->predict >= 2 || g->said_step < log(OCF_IOS_PREDICT_SLACK))) {
				unsigned n = g->ahead < 1 ? 1 : g->ahead > 8 ? 8 : g->ahead;

				z = fmax(z, g->said * exp(-(double)n * (g->said_step + log(OCF_IOS_PREDICT_SLACK))));
			}
			lo = fmax(lo, z * exp(-b));
		}
		g->lo = fmin(lo, z);
		g->zoom = z;
		g->how = OCF_IOS_PREDICTED;
		return;
	}
	/* not ramping: the frames get its last zoom until a command comes (a zoom out's ramp may start: its bound) */
	g->zoom = g->rest;
	g->lo = ocf_ios_zoom_floor(g->rest, target, g->predict);
}

void
ocf_ios_zoom_predicted_video(struct ocf_ios_guess *g, double predicted, double target, bool video)
{
	double z = g->zoom, lo = g->lo;
	bool guessed = g->how == OCF_IOS_GUESS && g->predict != 0;

	ocf_ios_zoom_predicted(g, predicted, target);
	if (video && guessed && predicted == 0) {
		g->zoom = z, g->lo = lo;        /* the last steps carried on, not the last said */
	}
}

void
ocf_picture_means(const uint8_t *picture, size_t stride, uint32_t width, uint32_t height, double frac, struct ocf_means *m)
{
	uint64_t y = 0, cb = 0, cr = 0, ny = 0, nc = 0, q = 0, qq = 0;
	uint32_t w, h, x0, y0;
	const uint8_t *chroma;

	m->y = 0, m->cb = 128, m->cr = 128, m->sy = 0;
	frac = frac > 0 && frac < 1 ? frac : 1;
	w = (uint32_t)(width * frac) & ~1u, h = (uint32_t)(height * frac) & ~1u;
	if (picture == NULL || w < 16 || h < 16) {
		return;
	}
	chroma = picture + stride * height;
	x0 = ((width - w) / 2) & ~1u, y0 = ((height - h) / 2) & ~1u;
	for (uint32_t r = y0; r < y0 + h; r += 16) {
		const uint8_t *row = picture + (size_t)r * stride, *crow = chroma + (size_t)(r / 2) * stride;

		for (uint32_t x = x0; x < x0 + w; x += 16) {
			/* the spread of the means of 2x2 pixels (camera-lens43: the sensors' noise halved, a dark ultra-wide's) */
			uint32_t four = (uint32_t)row[x] + row[x + 1] + row[x + stride] + row[x + stride + 1];

			y += row[x];
			cb += crow[x], cr += crow[x + 1];
			q += four, qq += (uint64_t)four * four;
			ny++, nc++;
		}
	}
	m->y = (double)y / (double)ny, m->cb = (double)cb / (double)nc, m->cr = (double)cr / (double)nc;
	{
		double mq = (double)q / (double)ny, vq = (double)qq / (double)ny - mq * mq;

		m->sy = vq > 0 ? sqrt(vq) / 4 : 0;
	}
}

void
ocf_blend_start(struct ocf_blend *b, const struct ocf_means *ref, uint64_t now_ns)
{
	b->on = true;
	b->from_ns = now_ns;
	b->ref = *ref;
}

bool
ocf_blend_step(struct ocf_blend *b, const struct ocf_means *cur, uint64_t now_ns, struct ocf_tone *t)
{
	double w, g, dcb, dcr, dy = 0;
	uint64_t over = b->ns != 0 ? b->ns : OCF_BLEND_NS;

	t->gain_q12 = 4096, t->dcb = 0, t->dcr = 0, t->dy = 0;
	if (!b->on) {
		return false;
	}
	if (now_ns - b->from_ns >= over) {
		b->on = false;
		return false;
	}
	if (cur->y < 4 || b->ref.y < 4) {
		return false;   /* a black picture: nothing to match */
	}
	w = 1 - ocf_ease(now_ns - b->from_ns, over);
	g = b->ref.y / cur->y;
	g = g > OCF_BLEND_GAIN_MAX ? OCF_BLEND_GAIN_MAX : g < 1 / OCF_BLEND_GAIN_MAX ? 1 / OCF_BLEND_GAIN_MAX : g;
	if (b->spread && b->ref.sy >= OCF_BLEND_SPREAD_MIN && cur->sy >= OCF_BLEND_SPREAD_MIN) {
		/* camera-lens43: the spread's ratio, and the offset that then brings the mean to the old's */
		g = b->ref.sy / cur->sy;
		g = fmin(fmax(g, 1 / OCF_BLEND_SPREAD_MAX), OCF_BLEND_SPREAD_MAX);
		dy = b->ref.y - b->black - (cur->y - b->black) * g;
		dy = dy > OCF_BLEND_Y_MAX ? OCF_BLEND_Y_MAX : dy < -OCF_BLEND_Y_MAX ? -OCF_BLEND_Y_MAX : dy;
	}
	g = pow(g, w);
	dy *= w;
	dcb = (b->ref.cb - (128 + (cur->cb - 128) * g)) * w;
	dcr = (b->ref.cr - (128 + (cur->cr - 128) * g)) * w;
	dcb = dcb > OCF_BLEND_CHROMA_MAX ? OCF_BLEND_CHROMA_MAX : dcb < -OCF_BLEND_CHROMA_MAX ? -OCF_BLEND_CHROMA_MAX : dcb;
	dcr = dcr > OCF_BLEND_CHROMA_MAX ? OCF_BLEND_CHROMA_MAX : dcr < -OCF_BLEND_CHROMA_MAX ? -OCF_BLEND_CHROMA_MAX : dcr;
	t->gain_q12 = (uint32_t)lround(g * 4096);
	t->dcb = (int)lround(dcb), t->dcr = (int)lround(dcr);
	t->dy = (int)lround(dy);
	return t->gain_q12 != 4096 || t->dcb != 0 || t->dcr != 0 || t->dy != 0;
}

enum ocf_member_do
ocf_member_do(bool primary, bool off, unsigned every, uint64_t tick, bool share)
{
	if (primary || (!off && (every <= 1 || tick % every == 0))) {
		return OCF_MEMBER_GIVE;
	}
	return share && tick % OCF_SHARE_EVERY == 0 ? OCF_MEMBER_SHARE : OCF_MEMBER_NONE;
}

bool
ocf_dark_keeps(bool on, bool given_back)
{
	return on && !given_back;
}

bool
ocf_dark_takes(bool new_front, bool running_front)
{
	return new_front || !running_front;
}

bool
ocf_dark_due(uint64_t given, uint64_t tick, unsigned every)
{
	return given < OCF_DARK_FIRST || every <= 1 || tick % every == 0;
}

enum ocf_second_how
ocf_second_how(bool on, bool dead, bool wanted, bool new_front, bool hub_wide, bool hub_front)
{
	if (!on || dead || !wanted) {
		return OCF_SECOND_NO;
	}
	if (new_front && hub_wide) {
		return OCF_SECOND_JOIN;
	}
	if (!new_front && hub_front) {
		return OCF_SECOND_SWAP;
	}
	return OCF_SECOND_NO;
}

bool
ocf_second_late(uint64_t asked_ns, uint64_t last_ns, uint64_t now_ns)
{
	if (asked_ns == 0) {
		return false;   /* not asked of the host yet */
	}
	if (last_ns == 0 || last_ns < asked_ns) {
		return now_ns > asked_ns && now_ns - asked_ns > OCF_SECOND_FIRST_NS;
	}
	return now_ns > last_ns && now_ns - last_ns > OCF_SECOND_STALL_NS;
}

unsigned
ocf_still_plan(bool pre, bool pre_on_streaming, unsigned n_bracket, const bool *bracket_on_streaming,
    const int32_t *bracket_exposure, const int32_t *bracket_bias, struct ocf_still_frame *out, unsigned max)
{
	unsigned n = 0;

	if (out == NULL || max == 0) {
		return 0;
	}
	if (!pre && n_bracket == 0) {
		out[0] = (struct ocf_still_frame){ .sequence = -1, .exposure = -1 };
		return 1;
	}
	if (pre) {
		out[n++] = (struct ocf_still_frame){ .sequence = 0, .pre_bracket = true, .on_streaming = pre_on_streaming,
		    .exposure = -1 };
	}
	for (unsigned i = 0; i < n_bracket && n < max; i++) {
		out[n++] = (struct ocf_still_frame){ .sequence = (int32_t)i + 1,
		    .on_streaming = bracket_on_streaming != NULL && bracket_on_streaming[i],
		    .exposure = bracket_exposure != NULL ? bracket_exposure[i] : -1,
		    .bias_milli = bracket_bias != NULL ? bracket_bias[i] : 0 };
	}
	return n;
}

int
ocf_still_evm(struct ocf_still_frame *plan, unsigned n, int32_t bias_milli)
{
	unsigned bracket = 0;
	int at = -1;

	if (plan == NULL || bias_milli >= 0) {
		return -1;
	}
	for (unsigned i = 0; i < n; i++) {
		if (plan[i].bias_milli < 0) {
			return -1;      /* CMCapture asked for one itself */
		}
		if (plan[i].sequence > 0) {
			bracket++;
			if (!plan[i].on_streaming) {
				at = (int)i;
			}
		}
	}
	if (bracket < 2 || at < 0) {
		return -1;
	}
	plan[at].bias_milli = bias_milli;
	return at;
}

enum ocf_still_take
ocf_still_take(int32_t slot_bias, int32_t frame_bias, unsigned waited, unsigned max)
{
	if (slot_bias == 0) {
		return frame_bias == 0 ? OCF_STILL_TAKE : OCF_STILL_WAIT;
	}
	if ((slot_bias < 0 && frame_bias < 0) || (slot_bias > 0 && frame_bias > 0)) {
		return OCF_STILL_TAKE;
	}
	return waited >= max ? OCF_STILL_TAKE_UNCONFIRMED : OCF_STILL_WAIT;
}

static void
put_u16(uint8_t *at, unsigned v)
{
	at[0] = (uint8_t)(v & 0xffu);
	at[1] = (uint8_t)(v >> 8);
}

/* An even tile side covering SIDE in COUNT tiles. */
static unsigned
ltm_tile(uint32_t side, unsigned count)
{
	unsigned t = (side + count - 1) / count;

	return t + (t & 1u);
}

/* A version 4 LTM blob for WIDTH x HEIGHT whose every tile has CURVE (ENTRIES values); BYTES its size. */
static size_t
ltm_blob(uint8_t *out, size_t cap, uint32_t width, uint32_t height, const unsigned *curve, unsigned entries)
{
	const unsigned column = entries * 2u, row = OCF_LTM_GRID_X * column;
	const unsigned header[12] = { 4, OCF_LTM_GRID_X, OCF_LTM_GRID_Y, row, column, 0, 0, 0, 0,
	                              ltm_tile(width, OCF_LTM_GRID_X), ltm_tile(height, OCF_LTM_GRID_Y), entries };
	const size_t bytes = OCF_LTM_HEADER + (size_t)OCF_LTM_GRID_X * OCF_LTM_GRID_Y * column;
	uint8_t *at;

	if (out == NULL || cap < bytes) {
		return 0;
	}
	at = out + OCF_LTM_HEADER; /* after the check: an offset from NULL is undefined (the Mac's UBSan) */
	for (unsigned i = 0; i < 12; i++) {
		put_u16(out + 2 * i, header[i]);
	}
	for (unsigned t = 0; t < OCF_LTM_GRID_X * OCF_LTM_GRID_Y; t++) {
		for (unsigned e = 0; e < entries; e++, at += 2) {
			put_u16(at, curve[e]);
		}
	}
	return bytes;
}

size_t
ocf_ltm_neutral(uint8_t *out, size_t cap, uint32_t width, uint32_t height)
{
	unsigned curve[OCF_LTM_CURVE_ENTRIES];

	/* the square root (the header's comment): NRF's LTM kernel squares the frame, the tables take it back off */
	for (unsigned e = 0; e < OCF_LTM_CURVE_ENTRIES; e++) {
		curve[e] = (unsigned)(65535.0 * sqrt((double)e / (double)(OCF_LTM_CURVE_ENTRIES - 1)) + 0.5);
	}
	return ltm_blob(out, cap, width, height, curve, OCF_LTM_CURVE_ENTRIES);
}

double
ocf_tone_shoulder(double x, double gain)
{
	const double t = OCF_TONE_KNEE;
	double s, p;

	if (x <= 0.0) {
		return 0.0;
	}
	if (gain <= 1.0) {
		return x < 1.0 ? x : 1.0;
	}
	if (x <= t) {
		return x;
	}
	if (x >= gain) {
		return 1.0;
	}
	/* from the knee to GAIN (l = 1): 1 - (1 - s)^p, slope 1 at the knee (p = its span over the output's), 1.0 at the end */
	s = (x - t) / (gain - t);
	p = (gain - t) / (1.0 - t);
	return t + (1.0 - t) * (1.0 - pow(1.0 - s, p));
}

double
ocf_evm_tone_gain(unsigned ev0_y, unsigned evm_y, int32_t bias_milli, bool *measured)
{
	double nominal, g;

	if (measured != NULL) {
		*measured = false;
	}
	if (bias_milli >= 0) {
		return 1.0;
	}
	nominal = pow(2.0, -(double)bias_milli / 1000.0);
	if (evm_y >= 4u && ev0_y >= 4u) {
		g = ((double)ev0_y / (double)evm_y) * ((double)ev0_y / (double)evm_y);
		if (measured != NULL) {
			*measured = true;
		}
	} else {
		g = pow(nominal, 1.0 / 1.2);    /* a guess: the HAL's curve as a gamma of 2.4 (zm88: 68 / 39 at -2 EV) */
	}
	return g < 1.0 ? 1.0 : g > nominal ? nominal : g;
}

double
ocf_evm_level(unsigned ev0_y, unsigned evm_y, int32_t bias_milli)
{
	double g;

	if (bias_milli >= 0 || ev0_y < 4u || evm_y < 4u) {
		return 1.0;
	}
	g = (double)ev0_y / (double)evm_y / pow(2.0, -(double)bias_milli / 2000.0);
	return g < 0.5 ? 0.5 : g > 2.0 ? 2.0 : g;
}

unsigned
ocf_evm_levelled_y(unsigned evm_y, double gain)
{
	double y = (double)evm_y * gain + 0.5;

	return y >= 255.0 ? 255u : y <= 0.0 ? 0u : (unsigned)y;
}

size_t
ocf_ltm_gain(uint8_t *out, size_t cap, uint32_t width, uint32_t height, double gain)
{
	unsigned curve[OCF_LTM_GAIN_ENTRIES];

	for (unsigned e = 0; e < OCF_LTM_GAIN_ENTRIES; e++) {
		double l = (double)e / (double)(OCF_LTM_GAIN_ENTRIES - 1);

		curve[e] = (unsigned)(65535.0 * ocf_tone_shoulder(gain * l, gain) + 0.5);
	}
	return ltm_blob(out, cap, width, height, curve, OCF_LTM_GAIN_ENTRIES);
}

size_t
ocf_tone_curve_neutral(uint8_t *out, size_t cap)
{
	if (out == NULL || cap < OCF_TONE_CURVE_BYTES) {
		return 0;
	}
	put_u16(out, OCF_TONE_CURVE_POINTS);
	for (unsigned i = 0; i < OCF_TONE_CURVE_POINTS; i++) {
		put_u16(out + 2 + 2 * i, (i * 65535u + (OCF_TONE_CURVE_POINTS - 1) / 2) / (OCF_TONE_CURVE_POINTS - 1));
	}
	return OCF_TONE_CURVE_BYTES;
}

size_t
ocf_global_ltm_toe(uint8_t *out, size_t cap)
{
	size_t n = ocf_tone_curve_neutral(out, cap);

	if (n != 0) {
		put_u16(out + 2, 512);  /* below 1/256 a ratio above 1, most of gtcFinal's linear toe undone (the header) */
		put_u16(out + 4, 257);  /* 65535 / 255: the ratio 1 at 1/256 */

	}
	return n;
}

size_t
ocf_tone_curve_sqrt(uint8_t *out, size_t cap)
{
	if (out == NULL || cap < OCF_TONE_CURVE_BYTES) {
		return 0;
	}
	put_u16(out, OCF_TONE_CURVE_POINTS);
	for (unsigned i = 0; i < OCF_TONE_CURVE_POINTS; i++) {
		put_u16(out + 2 + 2 * i, (unsigned)(65535.0 * sqrt((double)i / (double)(OCF_TONE_CURVE_POINTS - 1)) + 0.5));
	}
	return OCF_TONE_CURVE_BYTES;
}

void
ocf_average_ltm_neutral(float out[OCF_AVERAGE_LTM_POINTS])
{
	for (unsigned i = 0; i < OCF_AVERAGE_LTM_POINTS; i++) {
		out[i] = (float)i * 65535.0f / (float)(OCF_AVERAGE_LTM_POINTS - 1);
	}
}

unsigned
ocf_agc(uint32_t header_gain)
{
	if (header_gain < OCF_GAIN_UNITY) {
		return OCF_GAIN_UNITY;
	}
	return header_gain > 0xffffu ? 0xffffu : header_gain;
}

size_t
ocf_ccm_identity(uint8_t *out, size_t cap)
{
	if (out == NULL || cap < OCF_CCM_BYTES) {
		return 0;
	}
	for (unsigned i = 0; i < OCF_CCM_FLOATS; i++) {
		float v = (i % 4u) == 0 ? 1.0f : 0.0f;

		memcpy(out + i * 4u, &v, 4);
	}
	return OCF_CCM_BYTES;
}

int
ocf_black_level(uint32_t pf)
{
	switch (pf) {
	case 0x34323066u: /* '420f' */
	case 0x34323266u: /* '422f' */
	case 0x34343466u: /* '444f' */
	case 0x78663230u: /* 'xf20' */
	case 0x78663232u: /* 'xf22' */
	case 0x78663434u: /* 'xf44' */
		return 0;
	default:
		return -1;
	}
}

unsigned
ocf_iso(uint32_t header_gain)
{
	uint64_t iso = ((uint64_t)header_gain * OCF_ISO_BASE + OCF_GAIN_UNITY / 2) / OCF_GAIN_UNITY;

	return iso > 0xffffffu ? 0xffffffu : (unsigned)iso;
}

double
ocf_brightness_value(double exposure_s, uint32_t header_gain, double f_number)
{
	return ocf_brightness_value_iso(exposure_s, (double)header_gain * OCF_ISO_BASE / OCF_GAIN_UNITY, f_number);
}

double
ocf_brightness_value_iso(double exposure_s, double iso, double f_number)
{
	double bv;

	if (!(exposure_s > 0.0) || !(f_number > 0.0) || !(iso > 0.0)) {
		return OCF_BV_OF_LUX_400;
	}
	bv = log2(f_number * f_number) - log2(exposure_s) - log2(iso / 3.125);
	return bv < OCF_BV_MIN ? OCF_BV_MIN : bv > OCF_BV_MAX ? OCF_BV_MAX : bv;
}

double
ocf_lux_of_bv(double bv)
{
	return 2.5 * exp2(bv + 5.0);
}

unsigned
ocf_focal_35mm(double equiv35_mm)
{
	return equiv35_mm > 0.0 && equiv35_mm < 100000.0 ? (unsigned)(equiv35_mm + 0.5) : 0;
}

void
ocf_motion_times(unsigned fps, unsigned exposure_lines, unsigned line_ns, unsigned rows, struct ocf_motion_times *out)
{
	unsigned long long interval_ns = 1000000000ull / (fps > 0 ? fps : 30);
	unsigned long long exposure_ns, readout_ns;

	out->exposure_estimated = exposure_lines == 0 || line_ns == 0;
	exposure_ns = out->exposure_estimated ? interval_ns / 2 : (unsigned long long)exposure_lines * line_ns;
	if (exposure_ns > interval_ns) {
		exposure_ns = interval_ns;
	}
	out->exposure_s = (double)(exposure_ns > 1000 ? exposure_ns : 1000) / 1e9;
	out->skew_estimated = line_ns == 0 || rows == 0;
	if (out->skew_estimated) {
		readout_ns = interval_ns * 3 / 4;
		if (readout_ns > 33000000ull) {
			readout_ns = 33000000ull;
		}
	} else {
		readout_ns = (unsigned long long)line_ns * rows;
	}
	if (readout_ns > interval_ns) {
		readout_ns = interval_ns;
	}
	readout_ns = (readout_ns + 500) / 1000; /* microseconds, rounded */
	out->skew_us = (int32_t)(readout_ns > 0 ? readout_ns : 1);
}

double
ocf_pts_offset_s(double crop_y, double readout_y, int32_t skew_us, int32_t raw_h)
{
	if (raw_h <= 0) {
		return -1;
	}
	return (crop_y - readout_y) * (double)skew_us / ((double)raw_h * 1e6);
}

static bool
still_lane_size(uint32_t w, uint32_t h)
{
	return w >= 16 && h >= 16 && w <= OCF_STILL_LANE_MAX_W && h <= OCF_STILL_LANE_MAX_H && !(w & 1) && !(h & 1);
}

bool
ocf_still_lane_on(uint32_t still_w, uint32_t still_h, uint32_t preview_w, uint32_t preview_h)
{
	return still_lane_size(still_w, still_h) && still_lane_size(preview_w, preview_h) &&
	    (uint64_t)still_w * still_h > (uint64_t)preview_w * preview_h;
}

int
ocf_still_slot_take(struct ocf_still_slots *r, size_t bytes)
{
	if (r == NULL || !r->ready || r->n == 0 || r->n > OCF_STILL_SLOTS_MAX || bytes == 0 || bytes > r->bytes) {
		return OCF_STILL_SLOT_NONE;
	}
	for (unsigned i = 0; i < r->n; i++) {
		if (!(r->busy & (1u << i))) {
			r->busy |= 1u << i;
			return (int)i;
		}
	}
	return OCF_STILL_SLOT_BUSY;
}

void
ocf_still_slot_give_back(struct ocf_still_slots *r, int slot)
{
	if (r != NULL && slot >= 0 && (unsigned)slot < OCF_STILL_SLOTS_MAX) {
		r->busy &= ~(1u << slot);
	}
}

bool
ocf_still_slot_can_ask(const struct ocf_still_slots *r)
{
	unsigned all;

	if (r == NULL || !r->ready || r->n == 0 || r->n > OCF_STILL_SLOTS_MAX) {
		return true;    /* no slots: the hub gives the still itself */
	}
	all = (1u << r->n) - 1u;
	return (r->busy & all) != all;
}

bool
ocf_still_lane_next(unsigned wanted, unsigned inflight, unsigned head, unsigned *slot)
{
	if (wanted <= inflight) {
		return false;
	}
	if (slot != NULL) {
		*slot = (head + inflight) % OCF_STILL_FRAMES_MAX;
	}
	return true;
}

void
ocf_band(size_t bytes, size_t align, unsigned bands, unsigned i, size_t *from, size_t *to)
{
	size_t chunk, a, b;

	if (bands == 0) {
		bands = 1;
	}
	if (align == 0) {
		align = 1;
	}
	chunk = (bytes + bands - 1) / bands;
	chunk = (chunk + align - 1) / align * align;
	a = (size_t)i * chunk;
	if (chunk != 0 && a / chunk != i) {
		a = bytes;      /* overflow: past the end */
	}
	a = a < bytes ? a : bytes;
	b = bytes - a < chunk ? bytes : a + chunk;
	*from = a, *to = b;
}

static bool
still_early_size(uint32_t w, uint32_t h)
{
	return w >= 16 && h >= 16 && w <= 16384 && h <= 16384 && !(w & 1) && !(h & 1);
}

bool
ocf_still_early_want(bool enabled, bool handler, uint32_t w, uint32_t h, uint32_t pf, bool have_pool)
{
	return enabled && handler && pf != 0 && still_early_size(w, h) && !have_pool;
}

bool
ocf_still_early_fits(uint32_t ew, uint32_t eh, uint32_t epf, uint32_t w, uint32_t h, uint32_t pf)
{
	return still_early_size(ew, eh) && epf != 0 && ew == w && eh == h && epf == pf;
}

uint64_t
ocf_pixel_bytes(uint32_t w, uint32_t h, uint32_t pf)
{
	uint64_t samples = (uint64_t)w * h;
	char kind = (char)(pf >> 24), last = (char)pf;

	if (w == 0 || h == 0) {
		return 0;
	}
	/* 4:2:2 ('...2') twice the luma's samples, 4:2:0 ('...0' and the rest) one and a half; 'x' formats 16 bits a sample */
	samples = last == '2' ? samples * 2 : samples * 3 / 2;
	return kind == 'x' ? samples * 2 : samples;
}

bool
ocf_make_room(uint64_t free_bytes, uint64_t buffer_bytes)
{
	return free_bytes >= buffer_bytes + OCF_MAKE_HEADROOM;
}

unsigned
ocf_still_early_count(unsigned have, uint64_t free_bytes, uint64_t buffer_bytes)
{
	uint64_t more;

	if (have >= OCF_STILL_EARLY_BUFFERS) {
		return OCF_STILL_EARLY_BUFFERS;
	}
	if (buffer_bytes == 0 || free_bytes <= OCF_MAKE_HEADROOM) {
		return have;
	}
	more = (free_bytes - OCF_MAKE_HEADROOM) / buffer_bytes;
	return more >= OCF_STILL_EARLY_BUFFERS - have ? OCF_STILL_EARLY_BUFFERS : have + (unsigned)more;
}

unsigned
ocf_top_up_count(unsigned have, uint64_t free_bytes, uint64_t file_bytes, uint64_t compressed_pages, uint64_t buffer_bytes)
{
	unsigned by_free = ocf_still_early_count(have, free_bytes, buffer_bytes);

	if (by_free > have || have >= OCF_STILL_EARLY_BUFFERS || buffer_bytes == 0) {
		return by_free;
	}
	if (compressed_pages >= OCF_TOP_UP_QUIET_PAGES || free_bytes < OCF_TOP_UP_FREE ||
	    free_bytes + file_bytes < buffer_bytes + OCF_TOP_UP_FILE_HEADROOM) {
		return have;
	}
	return have + 1;
}

unsigned
ocf_lens_warm_count(unsigned minimum, uint64_t free_bytes, uint64_t buffer_bytes)
{
	unsigned n = minimum < OCF_LENS_WARM_MAX ? minimum : OCF_LENS_WARM_MAX;

	if (buffer_bytes == 0 || free_bytes <= OCF_MAKE_HEADROOM) {
		return 0;
	}
	while (n > 0 && (OCF_LENS_WARM_BYTES / buffer_bytes < n || (free_bytes - OCF_MAKE_HEADROOM) / buffer_bytes < n)) {
		n--;
	}
	return n;
}

bool
ocf_jpeg_since(uint64_t total, uint64_t base)
{
	return total >= base + OCF_LIVE_JPEGS;
}

bool
ocf_reserve_ask_now(bool jpegs, bool share_photo, bool switching)
{
	return !switching && (share_photo || jpegs);
}

bool
ocf_switch_open(uint64_t open_ns, uint64_t now)
{
	return open_ns != 0 && now >= open_ns && now - open_ns < OCF_RESERVE_SWITCH_MAX_NS;
}

bool
ocf_maker_wait(bool switching, bool open, uint64_t waited_ns)
{
	return (switching || open) && waited_ns < OCF_RESERVE_SWITCH_MAX_NS;
}

bool
ocf_stall_report(uint64_t frames, uint64_t dropped)
{
	return frames >= OCF_STALL_FRAMES && dropped >= frames;
}

void
ocf_switch_begin(struct ocf_switch *w, uint64_t at_ns)
{
	*w = (struct ocf_switch){ .at_ns = at_ns };
}

bool
ocf_switch_frame(struct ocf_switch *w, uint64_t given_from, uint64_t now, uint32_t drops, uint32_t fresh)
{
	uint64_t took = now > given_from ? now - given_from : 0, since = now > w->at_ns ? now - w->at_ns : 0;
	uint64_t gap = w->last_ns != 0 && now > w->last_ns ? now - w->last_ns : 0;

	if (w->at_ns == 0 || w->steady || w->frames >= OCF_SWITCH_MAX) {
		return false;
	}
	if (w->frames++ == 0) {
		w->first_ns = since;
		w->steady_ns = since;
	}
	w->last_ns = now;
	if (took > w->max_ns) {
		w->max_ns = took;
	}
	if (gap > w->gap_max_ns) {
		w->gap_max_ns = gap;
	}
	w->drops += drops;
	w->fresh += fresh;
	if (took > OCF_SWITCH_SLOW_NS || drops != 0 || gap > OCF_SWITCH_GAP_NS) {
		if (w->n_late < OCF_SWITCH_LATE) {
			struct ocf_switch_late *l = &w->late[w->n_late++];

			l->at_ms = (uint32_t)(since / 1000000u);
			l->gap_ms = (uint16_t)(gap / 1000000u < 65535u ? gap / 1000000u : 65535u);
			l->took_ms = (uint16_t)(took / 1000000u < 65535u ? took / 1000000u : 65535u);
			l->sensor_ms = 0;
			l->drops = (uint16_t)(drops < 65535u ? drops : 65535u);
		}
		w->slow++;
		w->steady_ns = since;
		w->run = 0;
	} else if (++w->run >= OCF_SWITCH_STEADY) {
		w->steady = true;
	}
	return w->steady || w->frames == OCF_SWITCH_MAX;
}

void
ocf_optical_centre_offset(int aw, int ah, int pw, int ph, double *dx, double *dy)
{
	*dx = aw > 0 && pw > 0 ? (double)aw / pw : 1.0;
	*dy = ah > 0 && ph > 0 ? (double)ah / ph : 1.0;
}

unsigned
ocf_share_bound(unsigned per, unsigned lenses, unsigned pools, unsigned streaming)
{
	unsigned n = lenses > pools ? lenses : pools;

	if (streaming != 0 && n > streaming) {
		n = streaming;
	}
	return per * (n > 0 ? n : 1);
}

bool
ocf_secondary_off(bool config_off, bool secondary, bool lens, bool master_only)
{
	return config_off || (master_only && secondary && lens);
}

unsigned
ocf_share_streaming(unsigned lenses, unsigned off)
{
	unsigned on = lenses > off ? lenses - off : 1;

	if (lenses == 0) {
		return OCF_SHARE_STREAMING;
	}
	return on < OCF_SHARE_STREAMING ? on : OCF_SHARE_STREAMING;
}

void
ocf_fill_pattern(uint8_t *dst, size_t len, const uint8_t *pattern, unsigned unit)
{
	uint8_t word[8];
	size_t i = 0;

	if (dst == NULL || pattern == NULL || len == 0 || (unit != 1 && unit != 2 && unit != 4)) {
		return;
	}
	if (unit == 1) {
		memset(dst, pattern[0], len);
		return;
	}
	for (unsigned b = 0; b < 8; b++) {
		word[b] = pattern[b % unit];
	}
	/* the head byte by byte to an 8-byte boundary, keeping the pattern's phase from DST */
	while (i < len && ((uintptr_t)(dst + i) & 7u) != 0) {
		dst[i] = pattern[i % unit];
		i++;
	}
	if (i < len) {
		uint64_t w;
		uint8_t phased[8];

		for (unsigned b = 0; b < 8; b++) {
			phased[b] = word[(i + b) % unit];
		}
		memcpy(&w, phased, 8);
		for (; i + 8 <= len; i += 8) {
			memcpy(dst + i, &w, 8);
		}
	}
	for (; i < len; i++) {
		dst[i] = pattern[i % unit];
	}
}

bool
ocf_focal_matches(double frame_mm, double lens_mm)
{
	return frame_mm > 0.0 && lens_mm > 0.0 && fabs(frame_mm - lens_mm) <= lens_mm * OCF_FOCAL_MATCH;
}

void
ocf_frame_exposure(const struct oneios_camera_meta *m, struct ocf_frame_exposure *out)
{
	uint32_t k = m != NULL && m->magic == ONEIOS_CAMERA_META_MAGIC ? m->known & ONEIOS_CAMERA_META_ALL : 0;
	uint64_t iso;

	memset(out, 0, sizeof(*out));
	out->ae_stable = out->af_stable = out->awb_stable = true;      /* the constants a state not given keeps */
	out->known = k != 0;
	if (k == 0) {
		return;
	}
	out->boost = (k & ONEIOS_CAMERA_META_BOOST) && m->boost > 0 ? m->boost : 100u;
	if (k & ONEIOS_CAMERA_META_SENSITIVITY) {
		out->sensitivity = m->sensitivity;
		iso = ((uint64_t)m->sensitivity * out->boost + 50u) / 100u;
		out->iso = iso > 0xffffffu ? 0xffffffu : (unsigned)iso;
	}
	if (k & ONEIOS_CAMERA_META_EXPOSURE) {
		out->exposure_s = (double)m->exposure_ns / 1e9;
	}
	if (k & ONEIOS_CAMERA_META_FRAME_DURATION) {
		out->frame_s = (double)m->frame_ns / 1e9;
	}
	if (k & ONEIOS_CAMERA_META_APERTURE) {
		out->f_number = m->aperture_milli / 1000.0;
	}
	if (k & ONEIOS_CAMERA_META_FOCAL) {
		out->focal_mm = m->focal_um / 1000.0;
	}
	if (k & ONEIOS_CAMERA_META_AE_STATE) {
		unsigned a = m->ae_state;

		out->ae_stable = a == ONEIOS_CAMERA_AE_CONVERGED || a == ONEIOS_CAMERA_AE_LOCKED ||
		    a == ONEIOS_CAMERA_AE_FLASH_REQUIRED || a == ONEIOS_CAMERA_AE_INACTIVE;
		out->ae_locked = a == ONEIOS_CAMERA_AE_LOCKED;
		out->ae_limits = a == ONEIOS_CAMERA_AE_FLASH_REQUIRED;
	}
	if ((k & (ONEIOS_CAMERA_META_SENSITIVITY | ONEIOS_CAMERA_META_SENSITIVITY_MAX | ONEIOS_CAMERA_META_EXPOSURE |
	    ONEIOS_CAMERA_META_FRAME_DURATION)) == (ONEIOS_CAMERA_META_SENSITIVITY | ONEIOS_CAMERA_META_SENSITIVITY_MAX |
	    ONEIOS_CAMERA_META_EXPOSURE | ONEIOS_CAMERA_META_FRAME_DURATION) && m->sensitivity_max > 0 && m->frame_ns > 0 &&
	    m->sensitivity >= m->sensitivity_max && m->exposure_ns * 20u >= m->frame_ns * 19u) {
		out->ae_limits = true;
	}
	if (k & ONEIOS_CAMERA_META_AF_STATE) {
		unsigned a = m->af_state;

		out->af_stable = a == ONEIOS_CAMERA_AF_PASSIVE_FOCUSED || a == ONEIOS_CAMERA_AF_FOCUSED_LOCKED ||
		    a == ONEIOS_CAMERA_AF_INACTIVE;
		out->af_locked = a == ONEIOS_CAMERA_AF_FOCUSED_LOCKED;
	}
	if (k & ONEIOS_CAMERA_META_AWB_STATE) {
		unsigned a = m->awb_state;

		out->awb_stable = a == ONEIOS_CAMERA_AWB_CONVERGED || a == ONEIOS_CAMERA_AWB_LOCKED || a == ONEIOS_CAMERA_AWB_INACTIVE;
		out->awb_locked = a == ONEIOS_CAMERA_AWB_LOCKED;
	}
}

const char *
ocf_ae_state_name(unsigned state)
{
	static const char *const names[] = { "inactive", "searching", "converged", "locked", "flash required", "precapture" };

	return state < sizeof(names) / sizeof(names[0]) ? names[state] : "unknown";
}

const char *
ocf_af_state_name(unsigned state)
{
	static const char *const names[] = { "inactive", "passive scan", "passive focused", "active scan", "focused locked",
		"not focused locked", "passive unfocused" };

	return state < sizeof(names) / sizeof(names[0]) ? names[state] : "unknown";
}

const char *
ocf_awb_state_name(unsigned state)
{
	static const char *const names[] = { "inactive", "searching", "converged", "locked" };

	return state < sizeof(names) / sizeof(names[0]) ? names[state] : "unknown";
}

uint32_t
ocf_exposure_states(const struct oneios_camera_meta *m)
{
	uint32_t k = m != NULL && m->magic == ONEIOS_CAMERA_META_MAGIC ? m->known : 0, v = 0;

	if (k & ONEIOS_CAMERA_META_AE_STATE) {
		v |= 0x100u | m->ae_state;
	}
	if (k & ONEIOS_CAMERA_META_AF_STATE) {
		v |= (0x100u | m->af_state) << 9;
	}
	if (k & ONEIOS_CAMERA_META_AWB_STATE) {
		v |= (0x100u | m->awb_state) << 18;
	}
	return v;
}

int
ocf_frame_exposure_line(char *out, size_t cap, const struct oneios_camera_meta *m)
{
	struct ocf_frame_exposure e;
	uint32_t k;
	char iso[64], t[32], f[24], focal[24], gains[64], cct[24];

	ocf_frame_exposure(m, &e);
	if (!e.known) {
		return snprintf(out, cap, "the host's exposure: none given (an older kernel or host, or no capture result yet)");
	}
	k = m->known;
	if (k & ONEIOS_CAMERA_META_SENSITIVITY) {
		snprintf(iso, sizeof(iso), "ISO %u (sensitivity %u x boost %u%%%s)", e.iso, e.sensitivity, e.boost,
		    k & ONEIOS_CAMERA_META_BOOST ? "" : ", boost not given");
	} else {
		snprintf(iso, sizeof(iso), "ISO not given");
	}
	if (k & ONEIOS_CAMERA_META_EXPOSURE) {
		snprintf(t, sizeof(t), "%.1f ms", e.exposure_s * 1000.0);
	} else {
		snprintf(t, sizeof(t), "exposure not given");
	}
	if (k & ONEIOS_CAMERA_META_APERTURE) {
		snprintf(f, sizeof(f), "f/%.1f", e.f_number);
	} else {
		snprintf(f, sizeof(f), "f-number not given");
	}
	if (k & ONEIOS_CAMERA_META_FOCAL) {
		snprintf(focal, sizeof(focal), "%.1f mm", e.focal_mm);
	} else {
		snprintf(focal, sizeof(focal), "focal length not given");
	}
	if (k & ONEIOS_CAMERA_META_GAINS) {
		snprintf(gains, sizeof(gains), "gains R %.2f G %.2f B %.2f", m->gains_milli[0] / 1000.0,
		    (m->gains_milli[1] + m->gains_milli[2]) / 2000.0, m->gains_milli[3] / 1000.0);
	} else {
		snprintf(gains, sizeof(gains), "gains not given");
	}
	if (k & ONEIOS_CAMERA_META_CCT) {
		snprintf(cct, sizeof(cct), "%u K", m->cct_k);
	} else {
		snprintf(cct, sizeof(cct), "none");
	}
	return snprintf(out, cap, "the host's exposure: %s, %s, %s, %s, AE %s, AF %s, AWB %s, %s, CCT %s%s", iso, t, f, focal,
	    k & ONEIOS_CAMERA_META_AE_STATE ? ocf_ae_state_name(m->ae_state) : "not given",
	    k & ONEIOS_CAMERA_META_AF_STATE ? ocf_af_state_name(m->af_state) : "not given",
	    k & ONEIOS_CAMERA_META_AWB_STATE ? ocf_awb_state_name(m->awb_state) : "not given", gains,
	    cct, e.ae_limits ? " (AE limits reached)" : "");
}

bool
ocf_nv12_mean(const uint8_t *picture, size_t bytes, uint32_t width, uint32_t height, uint32_t stride,
    unsigned mean[OCF_MEANS])
{
	uint64_t sum[3] = { 0, 0, 0 }, bright[3] = { 0, 0, 0 }, n = 0;
	const uint8_t *chroma;

	if (picture == NULL || width < 2 || height < 2 || stride < width ||
	    (uint64_t)stride * height + (uint64_t)stride * (height / 2) > bytes) {
		return false;
	}
	chroma = picture + (size_t)stride * height;
	for (uint32_t y = 0; y < height; y += 4) {
		const uint8_t *line = picture + (size_t)stride * y, *c = chroma + (size_t)stride * (y / 2);

		for (uint32_t x = 0; x < width; x += 2) {
			unsigned v = line[x], cb = c[x], cr = c[x + 1];

			sum[0] += v;
			sum[1] += cb;
			sum[2] += cr;
			n++;
			if (v >= OCF_MEAN_BRIGHT_Y) {
				bright[0]++;
				bright[1] += cb;
				bright[2] += cr;
			}
		}
	}
	for (int i = 0; i < 3; i++) {
		mean[i] = (unsigned)(sum[i] / n);
	}
	mean[3] = (unsigned)bright[0];
	mean[4] = bright[0] != 0 ? (unsigned)(bright[1] / bright[0]) : 0;
	mean[5] = bright[0] != 0 ? (unsigned)(bright[2] / bright[0]) : 0;
	return true;
}

enum ocf_still_from
ocf_still_pick(const struct ocf_still_rec *own, const struct ocf_still_rec *sibling, uint32_t format_w, uint32_t format_h,
    struct ocf_still_rec *out)
{
	enum ocf_still_from from = OCF_STILL_NONE;

	if (own != NULL && own->w > 0 && own->h > 0) {
		*out = *own, from = OCF_STILL_OWN;
	} else if (sibling != NULL && sibling->w > 0 && sibling->h > 0) {
		*out = *sibling, from = OCF_STILL_SIBLING;
	} else if (format_w > 0 && format_h > 0) {
		*out = (struct ocf_still_rec){ .w = format_w, .h = format_h }, from = OCF_STILL_FORMAT;
	} else {
		*out = (struct ocf_still_rec){ 0 };
		return OCF_STILL_NONE;
	}
	if (out->pf == 0) {
		out->pf = OCF_STILL_PF_DEFAULT;     /* 10-bit: NRF downsamples it for its registration */
	}
	return from;
}

const char *
ocf_still_sibling_port(const char *port, unsigned i)
{
	static const char *const back[] = { "Back", "BackSuperWide", "BackTelephoto" };
	static const char *const front[] = { "Front", "FrontSuperWide" };
	const char *const *list;
	unsigned n;

	if (port == NULL) {
		return NULL;
	}
	if (strncmp(port, "Back", 4) == 0) {
		list = back, n = sizeof(back) / sizeof(back[0]);
	} else if (strncmp(port, "Front", 5) == 0) {
		list = front, n = sizeof(front) / sizeof(front[0]);
	} else {
		return NULL;
	}
	for (unsigned k = 0; k < n; k++) {
		if (strcmp(list[k], port) == 0) {
			continue;
		}
		if (i-- == 0) {
			return list[k];
		}
	}
	return NULL;
}

bool
ocf_pool_shareable(uint32_t w1, uint32_t h1, uint32_t pf1, unsigned bound1, uint32_t w2, uint32_t h2, uint32_t pf2,
    unsigned bound2)
{
	return w1 > 0 && h1 > 0 && pf1 != 0 && bound1 > 0 && w1 == w2 && h1 == h2 && pf1 == pf2 && bound1 == bound2;
}

unsigned
ocf_cover_class(uint32_t milli)
{
	return milli < 1000u ? 0u : milli < 3000u ? 1u : milli < 5000u ? 2u : 3u;
}

bool
ocf_cover_crosses(uint32_t from, uint32_t to)
{
	return from != 0 && to != 0 && ocf_cover_class(from) != ocf_cover_class(to);
}

bool
ocf_place_decide(bool placing, double full, double next, uint64_t changed_ns, uint64_t now)
{
	bool want = placing ? full >= next * OCF_PLACE_DOWN : full >= next;

	if (want != placing && changed_ns != 0 && now >= changed_ns && now - changed_ns < OCF_PLACE_DWELL_NS) {
		return placing;
	}
	return want;
}

uint64_t
ocf_cover_interval_ns(uint32_t fps)
{
	return fps >= 1 && fps <= 240 ? 1000000000ull / fps : 33333333ull;
}

uint64_t
ocf_cover_due(uint64_t last_ns, unsigned n, uint64_t interval_ns)
{
	return last_ns + (uint64_t)(n + 2) * interval_ns + interval_ns / 3;
}

unsigned
ocf_cover_late(uint64_t due_ns, uint64_t now_ns, uint64_t interval_ns)
{
	uint64_t late;

	if (interval_ns == 0 || now_ns <= due_ns) {
		return 0;
	}
	late = (now_ns - due_ns) / interval_ns;
	return late > 1000 ? 1000u : (unsigned)late;
}

/* where the glide goes for the picture of FIELD: its edge (OCF_HOLD_OVERSCAN), OCF_GLIDE_EDGE more placed for this
 * frame's own crop (camera-lens46) */
static double
master_glide_edge(const struct ocf_master_place *p, double field)
{
	return field * OCF_HOLD_OVERSCAN * (p->glide_next ? 1 : OCF_GLIDE_EDGE);
}

/*
 * camera-lens44's glide (OCF_GLIDE_HOLD_NS), before the frame is placed: whether it glides (P->glide_ns), FIELD the
 * HAL's picture's, Z iOS's crop of the frame. It starts at the first frame iOS zooms out (its next crop under this
 * one's) toward a target the picture does not reach, shown within OCF_GLIDE_ROOM of its edge; the cut (a wider
 * picture) ends it and its time is learned, the mean of the last four. 2: gliding; 1: within OCF_GLIDE_ACCEL_NS of the
 * cut (with P->glide_next still placed for the next crop); 0: neither.
 */
static int
master_glide_on(struct ocf_master_place *p, double field, double of_wide, double z, uint64_t now_ns)
{
	double reach = p->target > 0 ? of_wide * p->target : 0, edge = log(master_glide_edge(p, field));
	uint64_t hold = p->glide_hold_ns != 0 ? p->glide_hold_ns : OCF_GLIDE_HOLD_NS, gone;

	if (p->glide_ns != 0 && field < p->glide_field * 0.95) {
		gone = now_ns - p->glide_ns;
		if (gone < OCF_HOLD_MAX_NS) {
			p->glide_hold_ns = p->glides == 0 ? gone : (3 * hold + gone) / 4;
			p->glides++;
		}
		/* camera-lens49: the HAL's time from the zoom's send */
		if (p->glide_send && p->send_ns != 0 && now_ns > p->send_ns && now_ns - p->send_ns < OCF_HOLD_MAX_NS) {
			uint64_t cut = now_ns - p->send_ns, was = p->glide_cut_ns != 0 ? p->glide_cut_ns : OCF_GLIDE_CUT_NS;

			p->glide_cut_ns = p->glide_cuts == 0 ? cut : (3 * was + cut) / 4;
			p->glide_cuts++;
		}
		p->glide_end_ns = 0;
		p->glide_ns = 0;
		p->glided_ns = now_ns;
	}
	if (p->glided_ns != 0 && now_ns - p->glided_ns >= OCF_GLIDE_ACCEL_NS) {
		p->glided_ns = 0;
	}
	if (p->glided_ns != 0) {
		return p->glide ? 1 : 0;
	}
	if (!p->glide || !p->ease.on || !(reach > 0) || reach >= field * 0.98 || now_ns <= p->ease.last_ns ||
	    (p->glide_ns != 0 && now_ns - p->glide_ns > OCF_HOLD_MAX_NS)) {
		p->glide_ns = 0;
		return 0;
	}
	if (p->glide_ns == 0) {
		double next = p->z_next > 0 && p->z_next < z ? p->z_next : z;

		if (!(log(of_wide * next) < p->ease.x - 0.001) || (!p->glide_far && p->ease.x > edge + log(OCF_GLIDE_ROOM))) {
			return 0;       /* iOS has not moved yet, or far from the picture's edge */
		}
		p->glide_ns = p->ease.last_ns;
		p->glide_field = field;
		/* camera-lens49: its cut due a learned time after the zoom's send (the HAL's), not after iOS's first step */
		p->glide_end_ns = 0;
		if (p->glide_send && p->send_ns != 0 && p->glide_ns >= p->send_ns && p->glide_ns - p->send_ns < OCF_HOLD_MAX_NS) {
			uint64_t end = p->send_ns + (p->glide_cut_ns != 0 ? p->glide_cut_ns : OCF_GLIDE_CUT_NS);

			/* at least a frame's time: a cut already due glides in one */
			p->glide_end_ns = end > p->glide_ns + 33000000ull ? end : p->glide_ns + 33000000ull;
			hold = p->glide_end_ns - p->glide_ns;
		}
		/* camera-lens47: one pace from here to the edge by the cut (a pace caught up later, after the ease's slow
		 * first frames, gave zm165's 8x -> 0.5x steps of 3%, 6%, 10%, 13%, then a stand) */
		p->glide_pace = p->glide_far && p->ease.x > edge ? (p->ease.x - edge) / (double)hold : 0;
	}
	return 2;
}

/* and after the ease: S its, X_WAS what was shown the frame before (the log), LAST_NS when. What is shown moves to the
 * picture's edge (its field and OCF_HOLD_OVERSCAN) no faster than in even steps that get there at the cut */
static double
master_glide(struct ocf_master_place *p, double s, double field, double x_was, uint64_t last_ns, uint64_t now_ns)
{
	double edge = log(master_glide_edge(p, field)), x, x_min, frames;
	uint64_t hold = p->glide_hold_ns != 0 ? p->glide_hold_ns : OCF_GLIDE_HOLD_NS, gone, period;

	if (!(x_was > edge)) {
		return s;
	}
	gone = now_ns - p->glide_ns;
	period = now_ns - last_ns;
	period = period < 4000000 ? 4000000 : period > 100000000 ? 100000000 : period;
	if (p->glide_end_ns != 0) {
		/* camera-lens49: the time left to the cut due from the send */
		hold = p->glide_end_ns > p->glide_ns ? p->glide_end_ns - p->glide_ns : period;
	}
	frames = gone < hold ? (double)(hold - gone) / (double)period : 1;
	x_min = x_was - (x_was - edge) / (frames > 1 ? frames : 1);
	if (p->glide_pace > 0) {
		x_min = fmax(edge, x_was - p->glide_pace * (double)period);
	}
	if (p->glide_end_ns != 0) {
		/* camera-lens49: and never slower than even steps from here to the edge by the cut due from the send (the
		 * fixed pace is from where the glide began: iOS's slower first frames left the screen behind it for good, zm167's
		 * 8x -> 1x 3.59 at the cut where iOS cropped 2.61, then 34% a frame) */
		double left = p->glide_end_ns > now_ns ? (double)(p->glide_end_ns - now_ns) / (double)period : 1;

		x_min = fmin(x_min, fmax(edge, x_was - (x_was - edge) / (left > 1 ? left : 1)));
	}
	x = log(s);
	if (x < x_min) {
		p->ease.x = x_min;
		p->ease.v = x_min - x_was;
		return exp(x_min);
	}
	return s;
}

double
ocf_master_place(struct ocf_master_place *p, double k, double of_wide, double z, double z_lo, bool own, uint64_t now_ns,
    double *m, double *shown, bool *narrow, bool *forced)
{
	/* camera-lens44: gliding, the frame placed for the crop of the frame after (camera-lens46: P->glide_next only;
	 * the screen crops each frame by its own) */
	int glide = own ? master_glide_on(p, k * of_wide, of_wide, z, now_ns) : 0;
	double zg = glide != 0 && p->glide_next && p->z_next > 0 && p->z_next < z ? p->z_next : 0;
	double zc = zg > 0 ? fmax(zg, 1) : z > 1 ? z : 1, zl = zg > 0 ? zg : z_lo > 0 && z_lo < z ? z_lo : z;
	double asked = of_wide * (own ? zg > 0 ? zg : z : zc), field = k * of_wide;

	/* camera-lens48: what is shown moves only toward iOS's target, never back nor past it: iOS's own step against
	 * the way (the fudge's jump, 12% in at a 1x -> 0.5x's first step) and its overshoot (a 0.5x -> 1x's ramp to the
	 * model's 1.99, 1.12 of the wide, then its 2.0, 1.00) not followed: the screen stands */
	if (p->no_back && own && p->target > 0 && p->ease.on) {
		double was = exp(p->ease.x), to = of_wide * p->target;

		asked = fmin(fmax(asked, fmin(was, to)), fmax(was, to));
	}
	/* the least S under which a crop down to ZL still shows no black around the picture: OUT = F ZC / S <= max(ZL, 1)
	 * (camera-lens25, zm141: placed for a crop iOS had passed, the 5x's picture at 78% of the screen) */
	double floor = field * zc / (zl > 1 ? zl : 1), s, out, x_was = p->ease.x;
	uint64_t last_ns = p->ease.last_ns;

	*narrow = floor > asked * 1.005;
	p->narrow_ns = !*narrow ? 0 : p->narrow_ns != 0 ? p->narrow_ns : now_ns;
	if (*narrow) {
		double hold = field * OCF_HOLD_OVERSCAN;

		/* camera-lens48: zooming out from the field's own whole picture (the wide at 1x, its screen at the field),
		 * the hold's overscan would be a step in: no tighter than shown */
		if (p->no_back && own && p->target > 0 && p->ease.on && of_wide * p->target < exp(x_was) * 0.995) {
			hold = fmax(field, fmin(hold, exp(x_was)));
		}
		floor = now_ns - p->narrow_ns < OCF_HOLD_MAX_NS ? fmax(floor, hold) : 0;
	}
	/* camera-lens46: gliding, what is shown no wider than the glide's edge, nor tighter for it than shown before */
	if (glide == 2 && !p->glide_next && p->ease.on) {
		floor = fmax(floor, fmin(master_glide_edge(p, field), exp(x_was)));
		*narrow = *narrow || floor > asked * 1.005;
	}
	/* a zoom in of iOS's own the HAL's picture covers (camera-lens35, zm151's 0.5x -> 8x: iOS's crop 0.32 -> 0.94 in a
	 * frame, eased 9% a frame the picture was shown 0.18 of the field asked for 10 frames): at least OCF_COVER_IN of it,
	 * a fast zoom rather than a box */
	if (own && !p->no_cover_in && p->ease.on && log(asked) > p->ease.x && field * zc <= asked * 1.005) {
		floor = fmax(floor, asked * OCF_COVER_IN);
	}
	p->ease.own = own;      /* ASKED iOS's own zoom of the frame: its ramp followed (camera-lens30) */
	p->ease.glide = p->glide;
	s = ocf_zoom_ease_step(&p->ease, asked, floor, now_ns, forced);
	if (glide == 2) {
		s = master_glide(p, s, field, x_was, last_ns, now_ns);
	}
	*m = s / asked;
	*shown = s;
	/* the buffer's field F / OUT under iOS's crop ZC shows S: OUT = F ZC / S */
	out = k * of_wide * zc / s;
	return out > 0.995 && out < 1.005 ? 1 : out;
}

double
ocf_ios_place_lo_out(const struct ocf_ios_guess *g, double base, double z)
{
	double lo = g->lo > 0 && base > 0 ? g->lo / base : z;

	return lo < z ? lo : z;
}

double
ocf_ios_place_lo(const struct ocf_ios_guess *g, double base, double z)
{
	double lo = g->lo > 0 && base > 0 ? g->lo / base : z;

	if (g->how == OCF_IOS_KNOWN && lo >= 1) {
		return z;
	}
	return lo < z ? lo : z;
}

/* camera-lens48: iOS's fudge as knots (oneios_camera_formats.h ocf_ios_fudge) */
static bool
fudge_push(struct ocf_ios_fudge *t, double x, double y)
{
	if (t->n != 0 && !(x > t->x[t->n - 1])) {
		return true;    /* a cell's end, the next one's start */
	}
	if (t->n >= OCF_IOS_FUDGE_KNOTS) {
		return false;
	}
	t->x[t->n] = x, t->y[t->n] = y;
	t->n++;
	return true;
}

static bool
fudge_near(double a, double b)
{
	return fabs(a - b) <= 1e-5 * fmax(fabs(a), fabs(b));
}

bool
ocf_ios_fudge_learn(struct ocf_ios_fudge *t, ocf_ios_fudge_fn f, void *ctx)
{
	enum { CELLS = 6 * OCF_IOS_FUDGE_PER_OCTAVE };  /* OCF_IOS_FUDGE_LO to OCF_IOS_FUDGE_HI: 6 doublings */
	double xs[CELLS + 1], ys[CELLS + 1];
	bool same = true;

	t->n = 0;
	for (int i = 0; i <= CELLS; i++) {
		xs[i] = OCF_IOS_FUDGE_LO * exp2((double)i / OCF_IOS_FUDGE_PER_OCTAVE);
		ys[i] = f(ctx, xs[i]);
		if (!(ys[i] > 0) || !isfinite(ys[i])) {
			return false;
		}
		same = same && fudge_near(xs[i], ys[i]);
	}
	if (same) {
		return true;    /* the identity: no knots */
	}
	for (int i = 0; i < CELLS; i++) {
		double a = xs[i], b = xs[i + 1], ya = ys[i], yb = ys[i + 1], m = (a + b) / 2, ym = f(ctx, m);

		if (!fudge_push(t, a, ya)) {
			t->n = 0;
			return false;
		}
		if (fudge_near(ym, ya + (yb - ya) / 2) && fudge_near(f(ctx, a + (b - a) / 4), ya + (yb - ya) / 4)) {
			continue;       /* one line */
		}
		/* a break: bisected to the last C for which [A, C] is still one line (its middle and quarter on the chord: a
		 * float's F rounds too coarsely for a slope taken over a hair) */
		double lo = a, hi = b;

		for (int k = 0; k < 48; k++) {
			double c = (lo + hi) / 2, yc = f(ctx, c);

			if (fudge_near(f(ctx, (a + c) / 2), (ya + yc) / 2) &&
			    fudge_near(f(ctx, a + (c - a) / 4), ya + (yc - ya) / 4)) {
				lo = c;
			} else {
				hi = c;
			}
		}
		/* CMCapture's ranges are closed: F at HI is the range's; LO the last of the line before it */
		if (!fudge_push(t, lo, f(ctx, lo)) || (hi - lo < OCF_IOS_FUDGE_EPS * 4 && !fudge_push(t, hi, f(ctx, hi)))) {
			t->n = 0;
			return false;
		}
	}
	if (!fudge_push(t, xs[CELLS], ys[CELLS])) {
		t->n = 0;
		return false;
	}
	return true;
}

double
ocf_ios_fudge_apply(const struct ocf_ios_fudge *t, double z)
{
	unsigned lo = 0, hi;

	if (t == NULL || t->n < 2 || !(z > 0)) {
		return z;
	}
	if (z <= t->x[0]) {
		return z * t->y[0] / t->x[0];
	}
	if (z >= t->x[t->n - 1]) {
		return z * t->y[t->n - 1] / t->x[t->n - 1];
	}
	hi = t->n - 1;
	while (hi - lo > 1) {
		unsigned mid = (lo + hi) / 2;

		if (t->x[mid] <= z) {
			lo = mid;
		} else {
			hi = mid;
		}
	}
	return t->y[lo] + (t->y[hi] - t->y[lo]) * (z - t->x[lo]) / (t->x[hi] - t->x[lo]);
}

double
ocf_ios_fudge_min(const struct ocf_ios_fudge *t, double a, double b)
{
	double lo = a < b ? a : b, hi = a < b ? b : a, m = fmin(ocf_ios_fudge_apply(t, lo), ocf_ios_fudge_apply(t, hi));

	for (unsigned i = 0; t != NULL && t->n >= 2 && i < t->n; i++) {
		if (t->x[i] > lo && t->x[i] < hi) {
			m = fmin(m, t->y[i]);
		}
	}
	return m;
}

double
ocf_ios_fudge_remove(const struct ocf_ios_fudge *t, double y)
{
	if (t == NULL || t->n < 2 || !(y > 0)) {
		return y;
	}
	/* a range's segment first (F not the identity there; a jump's two knots are none): one that holds Y, else one
	 * within the selector's 1/1000 (camera-lens49: a continuous fudge's next segment holds it exactly) */
	for (int pass = 0; pass < 2; pass++) {
		double tol = pass == 0 ? 0 : 1e-3;

		for (unsigned i = 0; i + 1 < t->n; i++) {
			double x0 = t->x[i], x1 = t->x[i + 1], y0 = t->y[i], y1 = t->y[i + 1], lo = fmin(y0, y1), hi = fmax(y0, y1);

			if (x1 - x0 <= OCF_IOS_FUDGE_EPS * 4 || (fudge_near(x0, y0) && fudge_near(x1, y1)) || y1 == y0) {
				continue;
			}
			if (y >= lo * (1 - tol) && y <= hi * (1 + tol)) {
				double u = (y - y0) / (y1 - y0);

				return x0 + (x1 - x0) * (u < 0 ? 0 : u > 1 ? 1 : u);
			}
		}
	}
	return y;
}

double
ocf_ios_unfudge(const struct ocf_ios_fudge *t, double fudged, double ratio)
{
	if (!(fudged > 0)) {
		return fudged;
	}
	if (t != NULL && t->n >= 2) {
		return ocf_ios_fudge_remove(t, fudged);
	}
	return ratio > 0 ? fudged / ratio : fudged;
}

void
ocf_ios_guess_fudge(const struct ocf_ios_fudge *t, struct ocf_ios_guess *g)
{
	if (t == NULL || t->n < 2 || !(g->zoom > 0)) {
		return;
	}
	g->lo = g->lo > 0 ? ocf_ios_fudge_min(t, g->lo, g->zoom) : g->lo;
	g->zoom = ocf_ios_fudge_apply(t, g->zoom);
}
/* UNIT bytes a sample, its most significant byte the last (a 16-bit sample's high byte, little-endian) */
static void
luma_thumb_rows(const uint8_t *y, size_t stride, uint32_t width, uint32_t height, unsigned unit,
    uint8_t thumb[OCF_THUMB_W * OCF_THUMB_H], unsigned ty0, unsigned ty1)
{
	/* each sample the mean of its whole cell (camera-lens39: a 2x2 point each cell, 4 of zm156's 352 pixels, kept the
	 * sensor's noise and the texture's aliasing): OCF_THUMB_ROWS rows through it, every other pixel of each */
	for (unsigned ty = ty0; ty < ty1 && ty < OCF_THUMB_H; ty++) {
		size_t r0 = (size_t)((uint64_t)ty * height / OCF_THUMB_H), r1 = (size_t)((uint64_t)(ty + 1) * height / OCF_THUMB_H);

		r1 = r1 > r0 ? r1 : r0 + 1;
		for (unsigned tx = 0; tx < OCF_THUMB_W; tx++) {
			size_t c0 = (size_t)((uint64_t)tx * width / OCF_THUMB_W), c1 = (size_t)((uint64_t)(tx + 1) * width / OCF_THUMB_W);
			uint32_t sum = 0, n = 0;

			c1 = c1 > c0 ? c1 : c0 + 1;
			for (unsigned i = 0; i < OCF_THUMB_ROWS; i++) {
				const uint8_t *row = y + (r0 + (size_t)((2 * i + 1) * (r1 - r0) / (2 * OCF_THUMB_ROWS))) * stride +
				    (unit - 1);

				for (size_t c = c0; c < c1; c += 2) {
					sum += row[c * unit];
					n++;
				}
			}
			thumb[ty * OCF_THUMB_W + tx] = (uint8_t)((sum + n / 2) / n);
		}
	}
}

static void
luma_thumb(const uint8_t *y, size_t stride, uint32_t width, uint32_t height, unsigned unit,
    uint8_t thumb[OCF_THUMB_W * OCF_THUMB_H])
{
	luma_thumb_rows(y, stride, width, height, unit, thumb, 0, OCF_THUMB_H);
}

/* camera-zoom5: the thumbnail in OCF_THUMB_BANDS bands of its rows, run by APPLY (the scaler's helpers) */
struct thumb_job {
	const uint8_t *y;
	size_t stride;
	uint32_t width, height;
	uint8_t *thumb;
	unsigned unit;
};

static void
thumb_band(void *context, size_t band)
{
	const struct thumb_job *j = context;
	unsigned per = (OCF_THUMB_H + OCF_THUMB_BANDS - 1) / OCF_THUMB_BANDS;

	luma_thumb_rows(j->y, j->stride, j->width, j->height, j->unit, j->thumb, (unsigned)band * per, (unsigned)(band + 1) * per);
}

void
ocf_luma_thumb_apply(const uint8_t *y, size_t stride, uint32_t width, uint32_t height,
    uint8_t thumb[OCF_THUMB_W * OCF_THUMB_H], ocf_apply_fn apply)
{
	struct thumb_job j = { y, stride, width, height, thumb, 1 };

	if (apply == NULL) {
		luma_thumb(y, stride, width, height, 1, thumb);
		return;
	}
	apply(OCF_THUMB_BANDS, &j, thumb_band);
}

void
ocf_luma_thumb16_apply(const uint8_t *y, size_t stride, uint32_t width, uint32_t height,
    uint8_t thumb[OCF_THUMB_W * OCF_THUMB_H], ocf_apply_fn apply)
{
	struct thumb_job j = { y, stride, width, height, thumb, 2 };

	if (apply == NULL) {
		luma_thumb(y, stride, width, height, 2, thumb);
		return;
	}
	apply(OCF_THUMB_BANDS, &j, thumb_band);
}

void
ocf_luma_thumb(const uint8_t *y, size_t stride, uint32_t width, uint32_t height, uint8_t thumb[OCF_THUMB_W * OCF_THUMB_H])
{
	luma_thumb(y, stride, width, height, 1, thumb);
}

void
ocf_luma_thumb16(const uint8_t *y, size_t stride, uint32_t width, uint32_t height,
    uint8_t thumb[OCF_THUMB_W * OCF_THUMB_H])
{
	luma_thumb(y, stride, width, height, 2, thumb);
}

void
ocf_high_bytes(uint8_t *dst, const uint8_t *src16, uint32_t samples)
{
	for (uint32_t i = 0; i < samples; i++) {
		dst[i] = src16[2 * i + 1];
	}
}

/* a thumbnail as numbers, smoothed by [1 2 1] across and down (what is left of the noise; a sample's step) */
static void
thumb_smooth(const uint8_t *t, float *out)
{
	static __thread float across[OCF_THUMB_W * OCF_THUMB_H];

	for (int y = 0; y < OCF_THUMB_H; y++) {
		for (int x = 0; x < OCF_THUMB_W; x++) {
			int l = x > 0 ? x - 1 : x, r = x < OCF_THUMB_W - 1 ? x + 1 : x;

			across[y * OCF_THUMB_W + x] = (t[y * OCF_THUMB_W + l] + 2.0f * t[y * OCF_THUMB_W + x] + t[y * OCF_THUMB_W + r]) / 4;
		}
	}
	for (int y = 0; y < OCF_THUMB_H; y++) {
		int u = y > 0 ? y - 1 : y, d = y < OCF_THUMB_H - 1 ? y + 1 : y;

		for (int x = 0; x < OCF_THUMB_W; x++) {
			out[y * OCF_THUMB_W + x] = (across[u * OCF_THUMB_W + x] + 2 * across[y * OCF_THUMB_W + x] + across[d * OCF_THUMB_W + x]) / 4;
		}
	}
}

/* the middle FRAC (at most 1) of a smoothed thumbnail made its whole size (bilinear): a wider field made the narrower's */
static void
thumb_middle(float *t, double frac)
{
	static __thread float in[OCF_THUMB_W * OCF_THUMB_H];

	memcpy(in, t, sizeof(in));
	for (int y = 0; y < OCF_THUMB_H; y++) {
		double sy = (y + 0.5 - OCF_THUMB_H / 2.0) * frac + OCF_THUMB_H / 2.0 - 0.5;
		int y0 = (int)floor(sy), y1 = y0 + 1;
		double fy = sy - y0;

		y0 = y0 < 0 ? 0 : y0 > OCF_THUMB_H - 1 ? OCF_THUMB_H - 1 : y0;
		y1 = y1 < 0 ? 0 : y1 > OCF_THUMB_H - 1 ? OCF_THUMB_H - 1 : y1;
		for (int x = 0; x < OCF_THUMB_W; x++) {
			double sx = (x + 0.5 - OCF_THUMB_W / 2.0) * frac + OCF_THUMB_W / 2.0 - 0.5;
			int x0 = (int)floor(sx), x1 = x0 + 1;
			double fx = sx - x0;

			x0 = x0 < 0 ? 0 : x0 > OCF_THUMB_W - 1 ? OCF_THUMB_W - 1 : x0;
			x1 = x1 < 0 ? 0 : x1 > OCF_THUMB_W - 1 ? OCF_THUMB_W - 1 : x1;
			t[y * OCF_THUMB_W + x] = (float)((in[y0 * OCF_THUMB_W + x0] * (1 - fx) + in[y0 * OCF_THUMB_W + x1] * fx) * (1 - fy) +
			    (in[y1 * OCF_THUMB_W + x0] * (1 - fx) + in[y1 * OCF_THUMB_W + x1] * fx) * fy);
		}
	}
}

/* the correlation of BEFORE's middle, every ST-th sample each way (its mean MA, its spread VA: sum of squares about the
 * mean, over the same samples), and NOW's shifted by (SX, SY) samples: 1 the same picture up to its brightness and
 * contrast, 0 unrelated */
static double
thumb_ncc(const float *before, const float *now, int sx, int sy, int mx, int my, int st, double ma, double va)
{
	double sb = 0, sbb = 0, sab = 0;
	long n = 0;

	for (int y = my; y < OCF_THUMB_H - my; y += st) {
		const float *a = before + y * OCF_THUMB_W, *b = now + (y + sy) * OCF_THUMB_W + sx;

		for (int x = mx; x < OCF_THUMB_W - mx; x += st) {
			sb += b[x];
			sbb += (double)b[x] * b[x];
			sab += ((double)a[x] - ma) * b[x];
			n++;
		}
	}
	sbb -= sb * sb / (double)n;
	return va > 0 && sbb > 0 ? sab / sqrt(va * sbb) : 0;
}

/* BEFORE's middle (MX, MY in from its sides), every ST-th sample: its mean, its sum of squares about it, how many */
static long
thumb_spread(const float *a, int mx, int my, int st, double *ma, double *va)
{
	long n = 0;

	*ma = 0, *va = 0;
	for (int y = my; y < OCF_THUMB_H - my; y += st) {
		for (int x = mx; x < OCF_THUMB_W - mx; x += st) {
			*ma += a[y * OCF_THUMB_W + x];
			n++;
		}
	}
	*ma /= (double)n;
	for (int y = my; y < OCF_THUMB_H - my; y += st) {
		for (int x = mx; x < OCF_THUMB_W - mx; x += st) {
			*va += (a[y * OCF_THUMB_W + x] - *ma) * (a[y * OCF_THUMB_W + x] - *ma);
		}
	}
	return n;
}

/* the parabola's minimum through three costs, -0.5..0.5 of a sample from the middle */
static double
sub_sample(double l, double c, double r)
{
	double den = l - 2 * c + r, o = den > 1e-9 ? (l - r) / (2 * den) : 0;

	return o < -0.5 ? -0.5 : o > 0.5 ? 0.5 : o;
}

/* the scale of the search's step I (camera-lens43): OCF_ALIGN_SCALE_MIN up by OCF_ALIGN_SCALE_STEP, 1 in the middle */
static double
scale_at(int i)
{
	return 1 + (i - OCF_ALIGN_SCALES / 2) * OCF_ALIGN_SCALE_STEP;
}

bool
ocf_thumb_match(const uint8_t *before, const uint8_t *now, double fields, struct ocf_thumb_found *found)
{
	return ocf_thumb_match_scaled(before, now, fields, false, found);
}

/* camera-zoom5: one scale of the scaled match's search (a job of APPLY): every other shift on every other sample (the
 * first pass), or two shifts about the best each way on every sample (the second) */
struct scale_search {
	const float *a, *b0;
	double ma, va, ma2, va2;
	int first, cx, cy;              /* the second pass: its first scale and the first pass's best shift */
	bool second;
	double c[OCF_ALIGN_SCALES];
	int x[OCF_ALIGN_SCALES], y[OCF_ALIGN_SCALES];
	float sb[3][OCF_THUMB_W * OCF_THUMB_H];
};

static void
scale_search_one(void *context, size_t index)
{
	enum { RX = (int)(OCF_ALIGN_SEARCH_X * OCF_THUMB_W + 0.5), RY = (int)(OCF_ALIGN_SEARCH_Y * OCF_THUMB_H + 0.5) };
	enum { NS = OCF_ALIGN_SCALES };
	struct scale_search *q = context;
	int i = q->second ? q->first + (int)index : (int)index, k = (int)index;
	float local[OCF_THUMB_W * OCF_THUMB_H], *b = q->second ? q->sb[k] : local;
	double best = -2;
	int bx = 0, by = 0;

	if (i < 0 || i >= NS) {
		return;
	}
	memcpy(b, q->b0, sizeof(local));
	if (i != NS / 2) {
		thumb_middle(b, scale_at(i));
	}
	if (!q->second) {
		for (int sy = -RY; sy <= RY; sy += 2) {
			for (int sx = -RX; sx <= RX; sx += 2) {
				double c = thumb_ncc(q->a, b, sx, sy, RX, RY, 2, q->ma2, q->va2);

				if (c > best) {
					best = c, bx = sx, by = sy;
				}
			}
		}
	} else {
		for (int sy = q->cy - 2; sy <= q->cy + 2; sy++) {
			for (int sx = q->cx - 2; sx <= q->cx + 2; sx++) {
				double c;

				if (sx < -RX || sx > RX || sy < -RY || sy > RY) {
					continue;
				}
				c = thumb_ncc(q->a, b, sx, sy, RX, RY, 1, q->ma, q->va);
				if (c > best) {
					best = c, bx = sx, by = sy;
				}
			}
		}
	}
	q->c[k] = best, q->x[k] = bx, q->y[k] = by;
}

static void
apply_serial(size_t count, void *context, void (*work)(void *context, size_t index))
{
	for (size_t i = 0; i < count; i++) {
		work(context, i);
	}
}

bool
ocf_thumb_match_scaled(const uint8_t *before, const uint8_t *now, double fields, bool scaled,
    struct ocf_thumb_found *found)
{
	return ocf_thumb_match_scaled_apply(before, now, fields, scaled, found, NULL);
}

bool
ocf_thumb_match_scaled_apply(const uint8_t *before, const uint8_t *now, double fields, bool scaled,
    struct ocf_thumb_found *found, ocf_apply_fn apply)
{
	enum { RX = (int)(OCF_ALIGN_SEARCH_X * OCF_THUMB_W + 0.5), RY = (int)(OCF_ALIGN_SEARCH_Y * OCF_THUMB_H + 0.5) };
	enum { NS = OCF_ALIGN_SCALES };
	static __thread float a[OCF_THUMB_W * OCF_THUMB_H], b0[OCF_THUMB_W * OCF_THUMB_H], b[OCF_THUMB_W * OCF_THUMB_H];
	double best = -2, ma = 0, va = 0, s = 1, l, r, u, d;
	int bx = 0, by = 0, bi = NS / 2;
	long n;

	*found = (struct ocf_thumb_found){ 0, 0, 0, 0, NULL, 1 };
	if (!(fields >= 1 / OCF_ALIGN_FIELDS_MAX && fields <= OCF_ALIGN_FIELDS_MAX)) {
		found->why = "the two fields too far apart";
		return false;
	}
	/* both at the narrower field: the wider one's middle made its size (FIELDS: the new picture's zoom over the old's) */
	thumb_smooth(before, a);
	thumb_smooth(now, b0);
	if (fields > 1.002) {
		thumb_middle(a, 1 / fields);
	} else if (fields < 0.998) {
		thumb_middle(b0, fields);
	}
	/* how much picture there is to match: BEFORE's middle's spread */
	n = thumb_spread(a, RX, RY, 1, &ma, &va);
	if (sqrt(va / (double)n) < OCF_ALIGN_FLAT) {
		found->why = "a flat picture";
		return false;
	}
	found->unshifted = thumb_ncc(a, b0, 0, 0, RX, RY, 1, ma, va);
	if (!scaled) {
		memcpy(b, b0, sizeof(b));
		for (int sy = -RY; sy <= RY; sy++) {
			for (int sx = -RX; sx <= RX; sx++) {
				double c = thumb_ncc(a, b, sx, sy, RX, RY, 1, ma, va);

				if (c > best) {
					best = c, bx = sx, by = sy;
				}
			}
		}
	} else {
		/* camera-lens43: the new picture's scale too (zm158's 0.5x -> 1x: a 1.18 step at the cut). Every scale, every
		 * other shift on every other sample; then the best scale and its two neighbours at each sample, two shifts
		 * about the best each way. camera-zoom5: each scale a job of APPLY (the scaler's helpers; NULL: one after
		 * another), the same result */
		static __thread struct scale_search q;
		double ma2, va2, cb = -2, at[3];
		int ci = NS / 2, ax[3], ay[3];

		(void)thumb_spread(a, RX, RY, 2, &ma2, &va2);
		q.a = a, q.b0 = b0, q.ma = ma, q.va = va, q.ma2 = ma2, q.va2 = va2, q.second = false;
		for (int i = 0; i < NS; i++) {
			q.c[i] = -2;
		}
		(apply != NULL ? apply : apply_serial)(NS, &q, scale_search_one);
		for (int i = 0; i < NS; i++) {
			if (q.c[i] > cb) {
				cb = q.c[i], ci = i;
			}
		}
		q.cx = q.x[ci], q.cy = q.y[ci], q.first = ci - 1, q.second = true;
		q.c[0] = q.c[1] = q.c[2] = -2;
		(apply != NULL ? apply : apply_serial)(3, &q, scale_search_one);
		for (int k = 0; k < 3; k++) {
			at[k] = q.c[k], ax[k] = q.x[k], ay[k] = q.y[k];
		}
		{
			int k = at[0] > at[1] && at[0] >= at[2] ? 0 : at[2] > at[1] ? 2 : 1;

			best = at[k], bx = ax[k], by = ay[k], bi = ci + k - 1;
			memcpy(b, q.sb[k], sizeof(b));
			s = scale_at(bi);
			if (k == 1 && at[0] > -2 && at[2] > -2) {
				s += sub_sample(1 - at[0], 1 - at[1], 1 - at[2]) * OCF_ALIGN_SCALE_STEP;
			}
		}
	}
	found->ncc = best;
	found->scale = s;
	/* the best at the edge of the search (beyond it, or no match), too unlike, or not clearly better than none */
	if (bx == -RX || bx == RX || by == -RY || by == RY) {
		found->why = "at the search's edge";
		return false;
	}
	if (bi == 0 || bi == NS - 1) {
		found->why = "the scale at the search's edge";
		return false;
	}
	if (best < OCF_ALIGN_NCC) {
		found->why = "too unlike";
		return false;
	}
	if (1 - best > 0.8 * (1 - found->unshifted)) {
		found->why = "no better than unshifted";
		return false;
	}
	l = thumb_ncc(a, b, bx - 1, by, RX, RY, 1, ma, va), r = thumb_ncc(a, b, bx + 1, by, RX, RY, 1, ma, va);
	u = thumb_ncc(a, b, bx, by - 1, RX, RY, 1, ma, va), d = thumb_ncc(a, b, bx, by + 1, RX, RY, 1, ma, va);
	/* in the narrower field's samples (a sample of the scaled picture S of the new one's): the new picture's own
	 * width a fraction FIELDS of it when it is the wider */
	found->dx = (bx + sub_sample(1 - l, 1 - best, 1 - r)) * s / OCF_THUMB_W;
	found->dy = (by + sub_sample(1 - u, 1 - best, 1 - d)) * s / OCF_THUMB_H;
	if (fields < 1) {
		found->dx *= fields, found->dy *= fields;
	}
	return true;
}

static uint32_t
even_of(double v)
{
	long n = (long)(v + 0.5);

	return n < 0 ? 0 : (uint32_t)(n & ~1L);
}

void
ocf_scale_window(uint32_t frame_w, uint32_t frame_h, uint32_t *x, uint32_t *y, uint32_t *w, uint32_t *h, double scale)
{
	double cx = *x + *w / 2.0, cy = *y + *h / 2.0, s = scale;
	uint32_t nw, nh;

	if (*w < 2 || *h < 2 || *x + *w > frame_w || *y + *h > frame_h || !(s > 0) || fabs(s - 1) < 0.002) {
		return;
	}
	/* larger: as far as the room on the window's nearer side each way */
	s = fmin(s, fmin(fmin(cx, frame_w - cx) * 2 / *w, fmin(cy, frame_h - cy) * 2 / *h));
	s = s < 1 / OCF_ALIGN_ZOOM_MAX ? 1 / OCF_ALIGN_ZOOM_MAX : s;
	nw = even_of(*w * s), nh = even_of(*h * s);
	nw = nw < 2 ? 2 : nw > frame_w ? frame_w & ~1u : nw;
	nh = nh < 2 ? 2 : nh > frame_h ? frame_h & ~1u : nh;
	*x = even_of(fmax(0, fmin(cx - nw / 2.0, (double)frame_w - nw)));
	*y = even_of(fmax(0, fmin(cy - nh / 2.0, (double)frame_h - nh)));
	*x = *x + nw > frame_w ? frame_w - nw : *x;
	*y = *y + nh > frame_h ? frame_h - nh : *y;
	*w = nw, *h = nh;
}

bool
ocf_own_check_wanted(const struct ocf_own_check *c, double said, double asked, uint32_t camera)
{
	if (!(said > 0) || camera == 0) {
		return false;
	}
	if (c->fixed || (asked > 0 && fabs(said - asked) > asked * 0.005)) {
		return true;
	}
	return c->have && camera == c->last_camera && fabs(said - c->last_said) > c->last_said * 0.001;
}

double
ocf_own_check_frame(struct ocf_own_check *c, const uint8_t *thumb, double said, uint32_t camera)
{
	double fix = 1;

	if (thumb == NULL || !(said > 0) || camera == 0) {
		c->have = false, c->fixed = false;
		return 1;
	}
	if (c->have && camera == c->last_camera && c->last_zoom > 0 &&
	    (c->every || c->fixed || fabs(said - c->last_said) > c->last_said * 0.001)) {
		struct ocf_thumb_found m;
		bool found = ocf_thumb_match_scaled_apply(c->last, thumb, said / c->last_zoom, true, &m, c->apply);

		c->checked++;
		c->found = m;
		if (found && m.ncc >= OCF_OWN_CHECK_NCC && fabs(m.scale - 1) >= OCF_OWN_CHECK_MIN &&
		    fabs(m.scale - 1) <= OCF_OWN_CHECK_MAX) {
			fix = m.scale;
			c->fixed_frames++;
		}
	}
	memcpy(c->last, thumb, sizeof(c->last));
	c->last_said = said, c->last_zoom = said * fix, c->last_camera = camera;
	c->have = true, c->fixed = fix != 1;
	return fix;
}

unsigned
ocf_dissolve_alpha(uint64_t since_ns)
{
	if (since_ns >= OCF_DISSOLVE_NS) {
		return 0;
	}
	return (unsigned)lround(OCF_DISSOLVE_ALPHA * 256 * (1 - ocf_ease(since_ns, OCF_DISSOLVE_NS)));
}

void
ocf_dissolve(uint8_t *dst, size_t dst_stride, const uint8_t *old, size_t old_stride, uint32_t row_bytes, uint32_t rows,
    unsigned alpha_q8)
{
	uint32_t a = alpha_q8 > 256 ? 256 : alpha_q8, b = 256 - a;

	if (dst == NULL || old == NULL || a == 0) {
		return;
	}
	for (uint32_t r = 0; r < rows; r++) {
		uint8_t *d = dst + (size_t)r * dst_stride;
		const uint8_t *o = old + (size_t)r * old_stride;

		for (uint32_t i = 0; i < row_bytes; i++) {
			d[i] = (uint8_t)((o[i] * a + d[i] * b + 128) >> 8);
		}
	}
}

bool
ocf_dissolve_place(const double win0[4], const double pic0[4], const double win[4], const double pic[4],
    const uint32_t keep[4], uint32_t width, uint32_t height, uint32_t dst[4], double src[4])
{
	const double size[2] = { width, height };
	double lo[2], hi[2], a[2], b[2];

	for (int i = 0; i < 2; i++) {
		double s0, s;

		if (!(win0[i + 2] > 0) || !(win[i + 2] > 0) || !(pic0[i + 2] > 0) || !(pic[i + 2] > 0)) {
			return false;
		}
		/* a point F of the HAL's frame is shown at PIC + (F - WIN) S, S = PIC's size over WIN's */
		s0 = pic0[i + 2] / win0[i + 2], s = pic[i + 2] / win[i + 2];
		a[i] = s / s0;
		b[i] = pic[i] + (win0[i] - win[i] - pic0[i] / s0) * s;
		lo[i] = fmax(a[i] * keep[i] + b[i], 0);
		hi[i] = fmin(a[i] * (keep[i] + keep[i + 2]) + b[i], size[i]);
		lo[i] = ceil(lo[i] / 2) * 2, hi[i] = floor(hi[i] / 2) * 2;
		if (!(hi[i] >= lo[i] + 8)) {
			return false;
		}
		dst[i] = (uint32_t)lo[i], dst[i + 2] = (uint32_t)(hi[i] - lo[i]);
		src[i] = (lo[i] - b[i]) / a[i], src[i + 2] = (hi[i] - lo[i]) / a[i];
	}
	return true;
}

void
ocf_dissolve_feather(uint8_t *dst, size_t dst_stride, const uint8_t *old, size_t old_stride, uint32_t cols,
    uint32_t rows, unsigned unit, uint32_t feather, unsigned sides, unsigned alpha_q8)
{
	uint32_t a = alpha_q8 > 256 ? 256 : alpha_q8;

	if (dst == NULL || old == NULL || a == 0 || unit == 0 || cols == 0 || rows == 0) {
		return;
	}
	if (feather == 0 || sides == 0) {
		ocf_dissolve(dst, dst_stride, old, old_stride, cols * unit, rows, a);
		return;
	}
	for (uint32_t r = 0; r < rows; r++) {
		uint8_t *d = dst + (size_t)r * dst_stride;
		const uint8_t *o = old + (size_t)r * old_stride;
		uint32_t dy = UINT32_MAX, ar;

		dy = (sides & OCF_SIDE_TOP) != 0 ? r : dy;
		dy = (sides & OCF_SIDE_BOTTOM) != 0 && rows - 1 - r < dy ? rows - 1 - r : dy;
		/* the weight at a distance D from a side: (2D + 1) / 2F of A, the whole from F on */
		ar = dy >= feather ? a : (uint32_t)((uint64_t)a * (2 * dy + 1) / (2 * feather));
		if (ar == 0) {
			continue;
		}
		/* the sides' columns one by one, the middle's at the row's weight (as ocf_dissolve) */
		uint32_t fl = (sides & OCF_SIDE_LEFT) != 0 ? feather : 0, fr = (sides & OCF_SIDE_RIGHT) != 0 ? feather : 0;
		uint32_t br = 256 - ar;

		fl = fl < cols ? fl : cols;
		fr = fr < cols - fl ? fr : cols - fl;
		for (uint32_t i = fl * unit; i < (cols - fr) * unit; i++) {
			d[i] = (uint8_t)((o[i] * ar + d[i] * br + 128) >> 8);
		}
		for (uint32_t x = fl > 0 ? 0 : cols - fr; x < cols; x = x + 1 == fl ? cols - fr : x + 1) {
			uint32_t dx = UINT32_MAX, ap, bp;

			dx = (sides & OCF_SIDE_LEFT) != 0 ? x : dx;
			dx = (sides & OCF_SIDE_RIGHT) != 0 && cols - 1 - x < dx ? cols - 1 - x : dx;
			ap = dx >= feather ? ar : (uint32_t)((uint64_t)a * (2 * dx + 1) / (2 * feather));
			ap = ap < ar ? ap : ar;
			bp = 256 - ap;
			for (unsigned u = 0; u < unit; u++) {
				d[x * unit + u] = (uint8_t)((o[x * unit + u] * ap + d[x * unit + u] * bp + 128) >> 8);
			}
		}
	}
}

/* the weight of the old picture at a distance D from a feathered side: (2D + 1) / 2F of A, the whole from F on */
static uint32_t
feather_weight(uint32_t a, uint32_t d, uint32_t feather)
{
	return d >= feather ? a : (uint32_t)((uint64_t)a * (2 * d + 1) / (2 * feather));
}

void
ocf_dissolve_feather16(uint8_t *dst, size_t dst_stride, const uint8_t *old, size_t old_stride, uint32_t cols,
    uint32_t rows, unsigned unit, uint32_t feather, unsigned sides, unsigned alpha_q8)
{
	uint32_t a = alpha_q8 > 256 ? 256 : alpha_q8;

	if (dst == NULL || old == NULL || a == 0 || unit == 0 || cols == 0 || rows == 0) {
		return;
	}
	feather = sides != 0 ? feather : 0;
	for (uint32_t r = 0; r < rows; r++) {
		uint8_t *d = dst + (size_t)r * dst_stride;
		const uint8_t *o = old + (size_t)r * old_stride;
		uint32_t dy = UINT32_MAX, ar;

		dy = (sides & OCF_SIDE_TOP) != 0 ? r : dy;
		dy = (sides & OCF_SIDE_BOTTOM) != 0 && rows - 1 - r < dy ? rows - 1 - r : dy;
		ar = feather == 0 ? a : feather_weight(a, dy, feather);
		if (ar == 0) {
			continue;
		}
		/* the middle's columns at the row's weight, 16-bit samples aligned (camera-lens56: zm174's 13.4 ms a frame
		 * with a weight worked out for every sample), the sides' one by one */
		uint32_t fl = (sides & OCF_SIDE_LEFT) != 0 ? feather : 0, fr = (sides & OCF_SIDE_RIGHT) != 0 ? feather : 0;
		uint16_t *d16 = (uint16_t *)(void *)d;
		uint32_t br = 256 - ar;

		fl = fl < cols ? fl : cols;
		fr = fr < cols - fl ? fr : cols - fl;
		for (uint32_t i = fl * unit; i < (cols - fr) * unit; i++) {
			uint32_t v = (((uint32_t)o[i] << 8 | 0x80u) * ar + d16[i] * br + 128) >> 8;

			d16[i] = (uint16_t)(v & 0xffc0u);       /* ten bits in the sample's top (x420, xf20) */
		}
		for (uint32_t x = fl > 0 ? 0 : cols - fr; x < cols; x = x + 1 == fl ? cols - fr : x + 1) {
			uint32_t dx = UINT32_MAX, ap;

			dx = (sides & OCF_SIDE_LEFT) != 0 ? x : dx;
			dx = (sides & OCF_SIDE_RIGHT) != 0 && cols - 1 - x < dx ? cols - 1 - x : dx;
			ap = feather_weight(a, dx, feather);
			ap = ap < ar ? ap : ar;
			for (unsigned u = 0; u < unit; u++) {
				uint32_t i = x * unit + u, v = (((uint32_t)o[i] << 8 | 0x80u) * ap + d16[i] * (256 - ap) + 128) >> 8;

				d16[i] = (uint16_t)(v & 0xffc0u);
			}
		}
	}
}

void
ocf_align_window(uint32_t frame_w, uint32_t frame_h, uint32_t *x, uint32_t *y, uint32_t *w, uint32_t *h, double dx, double dy)
{
	double sx = dx * *w, sy = dy * *h, z = 1;
	double room_x = sx > 0 ? (double)frame_w - *x - *w : *x, room_y = sy > 0 ? (double)frame_h - *y - *h : *y;

	if (*x + *w > frame_w || *y + *h > frame_h || (fabs(sx) < 2 && fabs(sy) < 2)) {
		return;
	}
	/* not room enough: the window smaller about its middle, its sides freed for the shift */
	if (fabs(sx) > room_x) {
		z = fmax(z, *w / fmax(*w - 2 * (fabs(sx) - room_x), 2));
	}
	if (fabs(sy) > room_y) {
		z = fmax(z, *h / fmax(*h - 2 * (fabs(sy) - room_y), 2));
	}
	z = z > OCF_ALIGN_ZOOM_MAX ? OCF_ALIGN_ZOOM_MAX : z;
	if (z > 1.0001) {
		uint32_t nw = even_of(*w / z), nh = even_of(*h / z);

		*x += even_of((*w - nw) / 2.0), *y += even_of((*h - nh) / 2.0);
		*w = nw, *h = nh;
		sx /= z, sy /= z;       /* the same shift of what is shown */
	}
	/* never past the frame's edges */
	sx = sx < -(double)*x ? -(double)*x : sx > (double)frame_w - *x - *w ? (double)frame_w - *x - *w : sx;
	sy = sy < -(double)*y ? -(double)*y : sy > (double)frame_h - *y - *h ? (double)frame_h - *y - *h : sy;
	*x = sx < 0 ? *x - even_of(-sx) : *x + even_of(sx);
	*y = sy < 0 ? *y - even_of(-sy) : *y + even_of(sy);
}

/* camera-lens51v: CMCapture's ISP zoom of a frame (oneios_camera_formats.h, ocf_group_lens_zoom) */
double
ocf_ios_isp_zoom(double total, double reserved)
{
	double z = total / (1 + (reserved > 0 ? reserved : 0));

	return z > 1 ? z : 1;
}

double
ocf_group_lens_zoom(double zoom_factor, bool grouped, bool as_crop)
{
	if (!(zoom_factor >= 1)) {
		zoom_factor = 1;
	}
	return grouped && !as_crop ? 1 : zoom_factor;
}

uint64_t
ocf_sensor_pts_lag(struct ocf_sensor_pts *p, uint64_t sensor_ns, uint64_t arrival_ns)
{
	int64_t off = (int64_t)(arrival_ns - sensor_ns), lag;

	if (sensor_ns == 0) {
		return 0;
	}
	if (p->last_sensor_ns == 0 || sensor_ns <= p->last_sensor_ns || sensor_ns - p->last_sensor_ns > OCF_PTS_GAP_NS) {
		p->resets += p->last_sensor_ns != 0;
		p->lo_ns = off;
	} else {
		p->lo_ns += (int64_t)OCF_PTS_DRIFT_NS;
		p->lo_ns = off < p->lo_ns ? off : p->lo_ns;
	}
	p->last_sensor_ns = sensor_ns;
	lag = off - p->lo_ns;
	if (lag > (int64_t)OCF_PTS_LAG_MAX_NS) {
		p->resets++;
		p->lo_ns = off;
		lag = 0;
	}
	p->lag_max_ns = (uint64_t)lag > p->lag_max_ns ? (uint64_t)lag : p->lag_max_ns;
	return (uint64_t)lag;
}

double
ocf_limit_place(double k, double of_wide, double own, double z, double z_end)
{
	double r = k > 0 && of_wide > 0 && own > 0 ? own / (k * of_wide) : 1, f;

	if (!(r > 1.005) || r > OCF_LIMIT_RATIO_MAX || !(z_end > r)) {
		return k;
	}
	f = z > 1 ? log(z) / log(z_end) : 0;
	f = f > 1 ? 1 : f;
	return k * pow(r, f);
}

double
ocf_lens_place_exact(double field, double of_wide)
{
	return field > 0 && of_wide > 0 && field < of_wide ? field / of_wide : ocf_lens_place(field, of_wide);
}
