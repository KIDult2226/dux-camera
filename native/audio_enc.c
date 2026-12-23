#include <pulse/simple.h>
#include <pulse/error.h>
#include <fdk-aac/aacenc_lib.h>

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    pa_simple *stream;
} dx_pulse;

void *dx_pulse_open(int sample_rate, int channels, char *err, size_t err_len) {
    pa_sample_spec ss;
    ss.format = PA_SAMPLE_S16LE;
    ss.rate = (uint32_t)sample_rate;
    ss.channels = (uint8_t)channels;

    pa_buffer_attr attr;
    attr.maxlength = (uint32_t)-1;
    attr.tlength = (uint32_t)-1;
    attr.prebuf = (uint32_t)-1;
    attr.minreq = (uint32_t)-1;
    attr.fragsize = (uint32_t)(1024 * channels * (int)sizeof(int16_t));

    int error = 0;
    pa_simple *s = pa_simple_new(
        NULL,
        "duxcamera",
        PA_STREAM_RECORD,
        NULL,
        "camera-recording",
        &ss,
        NULL,
        &attr,
        &error);
    if (!s) {
        if (err && err_len)
            snprintf(err, err_len, "%s", pa_strerror(error));
        return NULL;
    }
    dx_pulse *p = (dx_pulse *)calloc(1, sizeof(*p));
    if (!p) {
        pa_simple_free(s);
        if (err && err_len)
            snprintf(err, err_len, "out of memory");
        return NULL;
    }
    p->stream = s;
    return p;
}

int dx_pulse_read(void *ctx, void *buf, size_t bytes, char *err, size_t err_len) {
    dx_pulse *p = (dx_pulse *)ctx;
    if (!p || !p->stream)
        return -1;
    int error = 0;
    if (pa_simple_read(p->stream, buf, bytes, &error) < 0) {
        if (err && err_len)
            snprintf(err, err_len, "%s", pa_strerror(error));
        return -1;
    }
    return 0;
}

void dx_pulse_close(void *ctx) {
    dx_pulse *p = (dx_pulse *)ctx;
    if (!p)
        return;
    if (p->stream)
        pa_simple_free(p->stream);
    free(p);
}

typedef struct {
    HANDLE_AACENCODER h;
    int channels;
    int frame_length;
} dx_aac;

static void set_err(char *err, size_t err_len, const char *what, AACENC_ERROR code) {
    if (err && err_len)
        snprintf(err, err_len, "%s failed (fdk error %d)", what, (int)code);
}

void *dx_aac_open(int sample_rate, int channels, int bitrate, char *err, size_t err_len) {
    HANDLE_AACENCODER h = NULL;
    AACENC_ERROR e = aacEncOpen(&h, 0, (UINT)channels);
    if (e != AACENC_OK) {
        set_err(err, err_len, "aacEncOpen", e);
        return NULL;
    }
#define SET_PARAM(what, param, value)                                                \
    do {                                                                             \
        e = aacEncoder_SetParam(h, (param), (value));                                \
        if (e != AACENC_OK) {                                                        \
            set_err(err, err_len, what, e);                                          \
            aacEncClose(&h);                                                         \
            return NULL;                                                             \
        }                                                                            \
    } while (0)

    SET_PARAM("AACENC_AOT", AACENC_AOT, AOT_AAC_LC);
    SET_PARAM("AACENC_SAMPLERATE", AACENC_SAMPLERATE, (UINT)sample_rate);
    SET_PARAM("AACENC_CHANNELMODE", AACENC_CHANNELMODE,
              channels == 2 ? MODE_2 : MODE_1);
    SET_PARAM("AACENC_CHANNELORDER", AACENC_CHANNELORDER, 1);
    SET_PARAM("AACENC_BITRATE", AACENC_BITRATE, (UINT)bitrate);
    SET_PARAM("AACENC_TRANSMUX", AACENC_TRANSMUX, TT_MP4_RAW);
    SET_PARAM("AACENC_AFTERBURNER", AACENC_AFTERBURNER, 0);
#undef SET_PARAM

    e = aacEncEncode(h, NULL, NULL, NULL, NULL);
    if (e != AACENC_OK) {
        set_err(err, err_len, "aacEncEncode init", e);
        aacEncClose(&h);
        return NULL;
    }
    AACENC_InfoStruct info;
    memset(&info, 0, sizeof(info));
    e = aacEncInfo(h, &info);
    if (e != AACENC_OK) {
        set_err(err, err_len, "aacEncInfo", e);
        aacEncClose(&h);
        return NULL;
    }
    dx_aac *c = (dx_aac *)calloc(1, sizeof(*c));
    if (!c) {
        aacEncClose(&h);
        if (err && err_len)
            snprintf(err, err_len, "out of memory");
        return NULL;
    }
    c->h = h;
    c->channels = channels;
    c->frame_length = (int)info.frameLength;
    return c;
}

int dx_aac_frame_length(void *ctx) {
    dx_aac *c = (dx_aac *)ctx;
    return c ? c->frame_length : 0;
}

int dx_aac_encode(void *ctx, const int16_t *pcm, int samples_per_ch, uint8_t *out,
                  int out_cap, char *err, size_t err_len) {
    dx_aac *c = (dx_aac *)ctx;
    if (!c || !pcm || !out)
        return -1;
    if (samples_per_ch != c->frame_length) {
        if (err && err_len)
            snprintf(err, err_len, "expected %d samples/ch, got %d",
                     c->frame_length, samples_per_ch);
        return -1;
    }
    AACENC_BufDesc in_desc;
    AACENC_BufDesc out_desc;
    AACENC_InArgs in_args;
    AACENC_OutArgs out_args;
    memset(&in_desc, 0, sizeof(in_desc));
    memset(&out_desc, 0, sizeof(out_desc));
    memset(&in_args, 0, sizeof(in_args));
    memset(&out_args, 0, sizeof(out_args));

    INT in_id = IN_AUDIO_DATA;
    INT out_id = OUT_BITSTREAM_DATA;
    INT in_elem = (INT)sizeof(INT_PCM);
    INT out_elem = 1;
    INT in_size = (INT)(samples_per_ch * c->channels * (int)sizeof(INT_PCM));
    INT out_size = (INT)out_cap;
    void *in_ptr = (void *)(uintptr_t)pcm;
    void *out_ptr = (void *)out;

    in_desc.numBufs = 1;
    in_desc.bufs = &in_ptr;
    in_desc.bufferIdentifiers = &in_id;
    in_desc.bufSizes = &in_size;
    in_desc.bufElSizes = &in_elem;

    out_desc.numBufs = 1;
    out_desc.bufs = &out_ptr;
    out_desc.bufferIdentifiers = &out_id;
    out_desc.bufSizes = &out_size;
    out_desc.bufElSizes = &out_elem;

    in_args.numInSamples = (INT)(samples_per_ch * c->channels);
    AACENC_ERROR e = aacEncEncode(c->h, &in_desc, &out_desc, &in_args, &out_args);
    if (e != AACENC_OK) {
        set_err(err, err_len, "aacEncEncode", e);
        return -1;
    }
    return (int)out_args.numOutBytes;
}

int dx_aac_flush(void *ctx, uint8_t *out, int out_cap, char *err, size_t err_len) {
    dx_aac *c = (dx_aac *)ctx;
    if (!c || !out)
        return -1;
    AACENC_BufDesc in_desc;
    AACENC_BufDesc out_desc;
    AACENC_InArgs in_args;
    AACENC_OutArgs out_args;
    memset(&in_desc, 0, sizeof(in_desc));
    memset(&out_desc, 0, sizeof(out_desc));
    memset(&in_args, 0, sizeof(in_args));
    memset(&out_args, 0, sizeof(out_args));

    INT out_id = OUT_BITSTREAM_DATA;
    INT out_elem = 1;
    INT out_size = (INT)out_cap;
    void *out_ptr = (void *)out;
    out_desc.numBufs = 1;
    out_desc.bufs = &out_ptr;
    out_desc.bufferIdentifiers = &out_id;
    out_desc.bufSizes = &out_size;
    out_desc.bufElSizes = &out_elem;
    in_args.numInSamples = -1;

    AACENC_ERROR e = aacEncEncode(c->h, &in_desc, &out_desc, &in_args, &out_args);
    if (e == AACENC_ENCODE_EOF)
        return 0;
    if (e != AACENC_OK) {
        set_err(err, err_len, "aacEncEncode flush", e);
        return -1;
    }
    return (int)out_args.numOutBytes;
}

void dx_aac_close(void *ctx) {
    dx_aac *c = (dx_aac *)ctx;
    if (!c)
        return;
    if (c->h)
        aacEncClose(&c->h);
    free(c);
}
