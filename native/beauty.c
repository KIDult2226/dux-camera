#include <errno.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <turbojpeg.h>
#include <unistd.h>

static inline float clampf(float v, float lo, float hi) {
    return v < lo ? lo : (v > hi ? hi : v);
}

static inline float smoothstepf(float e0, float e1, float x) {
    float t = clampf((x - e0) / (e1 - e0), 0.0f, 1.0f);
    return t * t * (3.0f - 2.0f * t);
}

static inline float luma(float r, float g, float b) {
    return 0.2126f * r + 0.7152f * g + 0.0722f * b;
}

static inline float skin_mask(float r, float g, float b) {
    float y = luma(r, g, b);
    float cb = (b - y) * 0.565f;
    float cr = (r - y) * 0.713f;
    float tone = smoothstepf(0.06f, 0.20f, y) * (1.0f - smoothstepf(0.86f, 0.99f, y));
    float chroma = smoothstepf(0.02f, 0.09f, cr) * (1.0f - smoothstepf(0.16f, 0.27f, cr));
    float cb_band = 1.0f - smoothstepf(-0.16f, -0.02f, cb);
    float order = smoothstepf(0.0f, 0.08f, r - g) * smoothstepf(0.0f, 0.10f, g - b);
    return clampf(tone * chroma * cb_band * order * 1.45f, 0.0f, 1.0f);
}

static inline void apply_look(float *r, float *g, float *b, float warmth,
                              float saturation, int mode) {
    float cr = *r;
    float cg = *g;
    float cb = *b;
    cr += 0.025f * warmth;
    cb -= 0.020f * warmth;
    if (mode > 1) {
        cg += 0.018f;
        cb += 0.014f;
        cr = cr * 0.975f + 0.5f * 0.025f;
        cg = cg * 0.975f + 0.5f * 0.025f;
        cb = cb * 0.975f + 0.5f * 0.025f;
    } else if (mode > 0) {
        cr += 0.022f;
        cg += 0.006f;
        cr = cr * 1.015f + 0.008f;
        cg = cg * 1.015f + 0.005f;
        cb = cb * 1.015f;
    }
    float l = luma(cr, cg, cb);
    cr = l + (cr - l) * saturation;
    cg = l + (cg - l) * saturation;
    cb = l + (cb - l) * saturation;
    *r = clampf(cr, 0.0f, 1.0f);
    *g = clampf(cg, 0.0f, 1.0f);
    *b = clampf(cb, 0.0f, 1.0f);
}

static _Thread_local float *mask_scratch = NULL;
static _Thread_local size_t mask_capacity = 0;

static float *ensure_mask(size_t count) {
    if (count > mask_capacity) {
        float *next = (float *)realloc(mask_scratch, count * sizeof(float));
        if (!next)
            return NULL;
        mask_scratch = next;
        mask_capacity = count;
    }
    return mask_scratch;
}

void dx_beauty_bgra(uint8_t *bgra, int width, int height, float smooth,
                    float whiten, float rosy, float warmth, float saturation,
                    int mode) {
    if (!bgra || width <= 0 || height <= 0)
        return;
    size_t w = (size_t)width;
    size_t h = (size_t)height;
    float *masks = ensure_mask(w * h);
    if (!masks) {
        // Fallback: apply global look without skin-selective processing.
        smooth = whiten = rosy = 0.0f;
    }
    if (masks) {
        for (size_t y = 0; y < h; ++y) {
            const uint8_t *row = bgra + y * w * 4;
            for (size_t x = 0; x < w; ++x) {
                float b = row[x * 4 + 0] * (1.0f / 255.0f);
                float g = row[x * 4 + 1] * (1.0f / 255.0f);
                float r = row[x * 4 + 2] * (1.0f / 255.0f);
                masks[y * w + x] = skin_mask(r, g, b);
            }
        }
    }
    int selective = (smooth + whiten + rosy) > 0.001f && masks != NULL;
    for (size_t y = 0; y < h; ++y) {
        for (size_t x = 0; x < w; ++x) {
            size_t idx = y * w + x;
            uint8_t *px = bgra + idx * 4;
            float b = px[0] * (1.0f / 255.0f);
            float g = px[1] * (1.0f / 255.0f);
            float r = px[2] * (1.0f / 255.0f);
            float mask = masks ? masks[idx] : 0.0f;
            if (selective) {
                float br = 0.20f * r;
                float bg = 0.20f * g;
                float bb = 0.20f * b;
                float bw = 0.20f;
                for (int dy = -1; dy <= 1; ++dy) {
                    int ny = (int)y + dy;
                    if (ny < 0)
                        ny = 0;
                    else if (ny >= (int)h)
                        ny = (int)h - 1;
                    for (int dx = -1; dx <= 1; ++dx) {
                        if (dx == 0 && dy == 0)
                            continue;
                        int nx = (int)x + dx;
                        if (nx < 0)
                            nx = 0;
                        else if (nx >= (int)w)
                            nx = (int)w - 1;
                        const uint8_t *np = bgra + ((size_t)ny * w + (size_t)nx) * 4;
                        float tb = np[0] * (1.0f / 255.0f);
                        float tg = np[1] * (1.0f / 255.0f);
                        float tr = np[2] * (1.0f / 255.0f);
                        float tap_mask = 0.35f + 0.65f * masks[(size_t)ny * w + (size_t)nx];
                        float weight = (dx == 0 || dy == 0) ? 0.11f : 0.075f;
                        float ww = weight * tap_mask;
                        br += tr * ww;
                        bg += tg * ww;
                        bb += tb * ww;
                        bw += ww;
                    }
                }
                br /= (bw > 0.001f ? bw : 0.001f);
                bg /= (bw > 0.001f ? bw : 0.001f);
                bb /= (bw > 0.001f ? bw : 0.001f);
                float edge = 1.0f - smoothstepf(0.06f, 0.22f, fabsf(luma(r, g, b) - luma(br, bg, bb)));
                float blend = smooth * mask * edge * 0.82f;
                r += (br - r) * blend;
                g += (bg - g) * blend;
                b += (bb - b) * blend;

                float lift = 0.25f * whiten * mask;
                r = r + (1.0f - (1.0f - r) * (1.0f - lift) - r) * 0.85f;
                g = g + (1.0f - (1.0f - g) * (1.0f - lift) - g) * 0.85f;
                b = b + (1.0f - (1.0f - b) * (1.0f - lift) - b) * 0.85f;

                float add = rosy * mask * 0.75f;
                r += 0.075f * add;
                g += 0.012f * add;
                b += 0.028f * add;
            }
            r = clampf(r, 0.0f, 1.0f);
            g = clampf(g, 0.0f, 1.0f);
            b = clampf(b, 0.0f, 1.0f);
            apply_look(&r, &g, &b, warmth, saturation, mode);
            px[0] = (uint8_t)(clampf(b, 0.0f, 1.0f) * 255.0f + 0.5f);
            px[1] = (uint8_t)(clampf(g, 0.0f, 1.0f) * 255.0f + 0.5f);
            px[2] = (uint8_t)(clampf(r, 0.0f, 1.0f) * 255.0f + 0.5f);
            px[3] = 255;
        }
    }
}

static void set_err(char *err, size_t err_len, const char *what, const char *detail) {
    if (err && err_len)
        snprintf(err, err_len, "%s: %s", what, detail ? detail : "unknown");
}

int dx_beauty_jpeg_file(const char *path, float smooth, float whiten, float rosy,
                        float warmth, float saturation, int mode, char *err,
                        size_t err_len) {
    if (!path) {
        set_err(err, err_len, "beauty jpeg", "null path");
        return -1;
    }
    FILE *f = fopen(path, "rb");
    if (!f) {
        set_err(err, err_len, "open jpeg", strerror(errno));
        return -1;
    }
    if (fseek(f, 0, SEEK_END) != 0) {
        fclose(f);
        set_err(err, err_len, "seek jpeg", "failed");
        return -1;
    }
    long length = ftell(f);
    if (length <= 0 || length > 128L * 1024 * 1024) {
        fclose(f);
        set_err(err, err_len, "jpeg size", "invalid");
        return -1;
    }
    rewind(f);
    unsigned char *jpg = (unsigned char *)malloc((size_t)length);
    if (!jpg) {
        fclose(f);
        set_err(err, err_len, "jpeg buffer", "out of memory");
        return -1;
    }
    if (fread(jpg, 1, (size_t)length, f) != (size_t)length) {
        free(jpg);
        fclose(f);
        set_err(err, err_len, "read jpeg", "short read");
        return -1;
    }
    fclose(f);

    tjhandle dec = tjInitDecompress();
    tjhandle enc = NULL;
    unsigned char *bgra = NULL;
    unsigned char *out = NULL;
    unsigned long out_size = 0;
    int result = -1;
    int width = 0;
    int height = 0;
    int subsamp = 0;
    int colorspace = 0;
    if (!dec) {
        set_err(err, err_len, "turbojpeg init", tjGetErrorStr());
        goto done;
    }
    if (tjDecompressHeader3(dec, jpg, (unsigned long)length, &width, &height,
                            &subsamp, &colorspace) != 0) {
        set_err(err, err_len, "jpeg header", tjGetErrorStr2(dec));
        goto done;
    }
    if (width <= 0 || height <= 0 || (long long)width * height > 100000000LL) {
        set_err(err, err_len, "jpeg dimensions", "invalid");
        goto done;
    }
    bgra = (unsigned char *)tjAlloc((size_t)width * (size_t)height * 4);
    if (!bgra) {
        set_err(err, err_len, "jpeg buffer", "out of memory");
        goto done;
    }
    if (tjDecompress2(dec, jpg, (unsigned long)length, bgra, width, width * 4,
                      height, TJPF_BGRA, TJFLAG_ACCURATEDCT) != 0) {
        set_err(err, err_len, "jpeg decode", tjGetErrorStr2(dec));
        goto done;
    }
    dx_beauty_bgra(bgra, width, height, smooth, whiten, rosy, warmth, saturation, mode);
    enc = tjInitCompress();
    if (!enc) {
        set_err(err, err_len, "turbojpeg compress init", tjGetErrorStr());
        goto done;
    }
    if (tjCompress2(enc, bgra, width, width * 4, height, TJPF_BGRA, &out,
                    &out_size, TJSAMP_420, 92, TJFLAG_ACCURATEDCT) != 0) {
        set_err(err, err_len, "jpeg encode", tjGetErrorStr2(enc));
        goto done;
    }
    {
        char tmp_path[4096];
        int n = snprintf(tmp_path, sizeof(tmp_path), "%s.dux.tmp", path);
        if (n <= 0 || (size_t)n >= sizeof(tmp_path)) {
            set_err(err, err_len, "jpeg temp path", "too long");
            goto done;
        }
        FILE *wf = fopen(tmp_path, "wb");
        if (!wf) {
            set_err(err, err_len, "write jpeg", strerror(errno));
            goto done;
        }
        int write_ok = fwrite(out, 1, (size_t)out_size, wf) == (size_t)out_size;
        if (fclose(wf) != 0)
            write_ok = 0;
        if (!write_ok) {
            unlink(tmp_path);
            set_err(err, err_len, "write jpeg", "short write");
            goto done;
        }
        if (rename(tmp_path, path) != 0) {
            unlink(tmp_path);
            set_err(err, err_len, "rename jpeg", strerror(errno));
            goto done;
        }
    }
    result = 0;

done:
    if (out && enc)
        tjFree(out);
    if (bgra)
        tjFree(bgra);
    if (enc)
        tjDestroy(enc);
    if (dec)
        tjDestroy(dec);
    free(jpg);
    return result;
}
