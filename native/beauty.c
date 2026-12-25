#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <linux/videodev2.h>
#include <math.h>
#include <poll.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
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
    float tone = smoothstepf(0.04f, 0.16f, y) * (1.0f - smoothstepf(0.88f, 1.0f, y));
    float chroma = smoothstepf(0.01f, 0.06f, cr) * (1.0f - smoothstepf(0.18f, 0.30f, cr));
    float cb_band = 1.0f - smoothstepf(-0.20f, -0.04f, cb);
    float order = smoothstepf(0.0f, 0.04f, r - g) * smoothstepf(0.0f, 0.05f, g - b);
    return clampf(tone * chroma * cb_band * order * 1.7f, 0.0f, 1.0f);
}

static inline void apply_look(float *r, float *g, float *b, float warmth,
                              float saturation, int mode) {
    // Natural (mode 0) with neutral warmth/saturation is the identity look:
    // leave every non-skin pixel untouched so beauty only edits the skin
    // mask and never adds a global warm cast or saturation shift.
    if (mode == 0 && fabsf(warmth) < 1e-6f && fabsf(saturation - 1.0f) < 1e-6f)
        return;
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

static _Thread_local float *beauty_rows = NULL;
static _Thread_local size_t beauty_rows_capacity = 0;
static _Thread_local uint8_t *beauty_row_active = NULL;
static _Thread_local size_t beauty_row_active_capacity = 0;

static float *ensure_beauty_rows(size_t floats) {
    if (floats > beauty_rows_capacity) {
        float *next = (float *)realloc(beauty_rows, floats * sizeof(float));
        if (!next)
            return NULL;
        beauty_rows = next;
        beauty_rows_capacity = floats;
    }
    return beauty_rows;
}

static uint8_t *ensure_beauty_active(size_t rows) {
    if (rows > beauty_row_active_capacity) {
        uint8_t *next = (uint8_t *)realloc(beauty_row_active, rows);
        if (!next)
            return NULL;
        beauty_row_active = next;
        beauty_row_active_capacity = rows;
    }
    return beauty_row_active;
}

static _Thread_local uint16_t *denoise_rows = NULL;
static _Thread_local size_t denoise_capacity = 0;
static _Thread_local uint8_t *denoise_luma = NULL;
static _Thread_local size_t denoise_luma_capacity = 0;

static uint16_t *ensure_denoise(size_t count) {
    if (count > denoise_capacity) {
        uint16_t *next = (uint16_t *)realloc(denoise_rows, count * sizeof(uint16_t));
        if (!next)
            return NULL;
        denoise_rows = next;
        denoise_capacity = count;
    }
    return denoise_rows;
}

static uint8_t *ensure_denoise_luma(size_t count) {
    if (count > denoise_luma_capacity) {
        uint8_t *next = (uint8_t *)realloc(denoise_luma, count * sizeof(uint8_t));
        if (!next)
            return NULL;
        denoise_luma = next;
        denoise_luma_capacity = count;
    }
    return denoise_luma;
}

static inline int luma_u8(const uint8_t *px) {
    return (54 * px[2] + 183 * px[1] + 19 * px[0]) >> 8;
}

/// Fast preview denoise: blur luminance with a 3x3 separable binomial while
/// keeping a fraction of the original luma detail, and leave chroma
/// (B-Y, G-Y, R-Y) untouched. Unlike a per-channel blur this cannot bleed
/// colour across edges or desaturate high-chroma areas.
void dx_denoise_bgra(uint8_t *bgra, int width, int height) {
    if (!bgra || width < 2 || height < 2)
        return;
    const size_t w = (size_t)width;
    const size_t h = (size_t)height;
    uint16_t *rows = ensure_denoise(w * h);
    uint8_t *luma_pixels = ensure_denoise_luma(w * h);
    if (!rows || !luma_pixels)
        return;
    // Compute each pixel's luma once into denoise_luma and reuse it for the
    // horizontal/vertical passes and the detail-preserving adjustment.
    for (size_t y = 0; y < h; ++y) {
        const uint8_t *row = bgra + y * w * 4;
        uint8_t *lrow = luma_pixels + y * w;
        uint16_t *dst = rows + y * w;
        for (size_t x = 0; x < w; ++x)
            lrow[x] = (uint8_t)luma_u8(row + x * 4);
        dst[0] = (uint16_t)(3 * lrow[0] + lrow[1]);
        for (size_t x = 1; x + 1 < w; ++x)
            dst[x] = (uint16_t)(lrow[x - 1] + 2 * lrow[x] + lrow[x + 1]);
        dst[w - 1] = (uint16_t)(lrow[w - 2] + 3 * lrow[w - 1]);
    }
    for (size_t y = 0; y < h; ++y) {
        size_t yu = y > 0 ? y - 1 : 0;
        size_t yd = y + 1 < h ? y + 1 : h - 1;
        uint8_t *row = bgra + y * w * 4;
        const uint16_t *ru = rows + yu * w;
        const uint16_t *rc = rows + y * w;
        const uint16_t *rd = rows + yd * w;
        const uint8_t *lrow = luma_pixels + y * w;
        for (size_t x = 0; x < w; ++x) {
            int yb = (int)((ru[x] + 2 * rc[x] + rd[x] + 8) >> 4);
            uint8_t *px = row + x * 4;
            int d = yb - (int)lrow[x];
            // Keep 3/8 of the original luma detail over the blurred luma,
            // applying the same delta to R/G/B so colour differences
            // (R-Y, B-Y) stay exactly unchanged.
            int adjust = (d * 5 + (d >= 0 ? 4 : -4)) / 8;
            int b = (int)px[0] + adjust;
            int g = (int)px[1] + adjust;
            int r = (int)px[2] + adjust;
            px[0] = (uint8_t)(b < 0 ? 0 : (b > 255 ? 255 : b));
            px[1] = (uint8_t)(g < 0 ? 0 : (g > 255 ? 255 : g));
            px[2] = (uint8_t)(r < 0 ? 0 : (r > 255 ? 255 : r));
            px[3] = 255;
        }
    }
}

static void beauty_h_row(const uint8_t *bgra, int width, int height, int y,
                         const float *masks, float *out, int radius) {
    (void)height;
    const uint8_t *row = bgra + (size_t)y * (size_t)width * 4;
    const float *mrow = masks + (size_t)y * (size_t)width;
    const float a = 0.274f;
    const float b = 0.402f;
    const int r = radius < 1 ? 1 : radius;
    for (int x = 0; x < width; ++x) {
        int xl = x - r;
        int xr = x + r;
        if (xl < 0) xl = 0;
        if (xr >= width) xr = width - 1;
        const uint8_t *pl = row + (size_t)xl * 4;
        const uint8_t *pc = row + (size_t)x * 4;
        const uint8_t *pr = row + (size_t)xr * 4;
        float ml = mrow[xl], mc = mrow[x], mr = mrow[xr];
        if (ml + mc + mr <= 0.0f) {
            out[x * 4 + 0] = 0.0f;
            out[x * 4 + 1] = 0.0f;
            out[x * 4 + 2] = 0.0f;
            out[x * 4 + 3] = 0.0f;
            continue;
        }
        float rv = a * ml * pl[2] + b * mc * pc[2] + a * mr * pr[2];
        float gv = a * ml * pl[1] + b * mc * pc[1] + a * mr * pr[1];
        float bv = a * ml * pl[0] + b * mc * pc[0] + a * mr * pr[0];
        out[x * 4 + 0] = rv;
        out[x * 4 + 1] = gv;
        out[x * 4 + 2] = bv;
        out[x * 4 + 3] = a * ml + b * mc + a * mr;
    }
}

void dx_beauty_bgra(uint8_t *bgra, int width, int height, float smooth,
                    float whiten, float rosy, float warmth, float saturation,
                    int mode) {
    if (!bgra || width <= 0 || height <= 0)
        return;
    const size_t w = (size_t)width;
    const size_t h = (size_t)height;
    const size_t count = w * h;
    const int selective = (smooth + whiten + rosy) > 0.001f;
    float *masks = NULL;
    uint8_t *row_active = NULL;
    if (selective) {
        masks = ensure_mask(count);
        row_active = ensure_beauty_active(h);
        if (!masks || !row_active) {
            smooth = whiten = rosy = 0.0f;
            masks = NULL;
        }
    }
    if (masks) {
        const int global_look = !(mode == 0 && fabsf(warmth) < 1e-6f
                                  && fabsf(saturation - 1.0f) < 1e-6f);
        for (size_t y = 0; y < h; ++y) {
            const uint8_t *row = bgra + y * w * 4;
            float *mout = masks + y * w;
            int active = 0;
            for (size_t x = 0; x < w; ++x) {
                const int bi = row[x * 4 + 0];
                const int gi = row[x * 4 + 1];
                const int ri = row[x * 4 + 2];
                // Cheap, conservative rejection before the float mask:
                // skin_mask requires r > g > b, y > 0.04 and cb < -0.04.
                const int yi = (54 * ri + 183 * gi + 19 * bi) >> 8;
                if (!(ri > gi && gi > bi && yi > 8 && bi + 14 < yi)) {
                    mout[x] = 0.0f;
                    continue;
                }
                float bl = bi * (1.0f / 255.0f);
                float g = gi * (1.0f / 255.0f);
                float r = ri * (1.0f / 255.0f);
                float m = skin_mask(r, g, bl);
                mout[x] = m;
                if (m > 0.0001f)
                    active = 1;
            }
            row_active[y] = (uint8_t)active;
        }
        int radius = (width + 1999) / 2000;
        if (radius < 1) radius = 1;
        if (radius > 3) radius = 3;
        const int ring = 2 * radius + 1;
        float *rows = ensure_beauty_rows((size_t)ring * w * 4);
        if (!rows) {
            masks = NULL;
            smooth = whiten = rosy = 0.0f;
        } else {
            const float a = 0.274f;
            const float b = 0.402f;
            int computed = -1;
            for (int y = 0; y < height; ++y) {
                int high = y + radius;
                if (high >= height) high = height - 1;
                while (computed < high) {
                    ++computed;
                    int slot = computed % ring;
                    if (!row_active[computed]) {
                        memset(rows + (size_t)slot * w * 4, 0,
                               w * 4 * sizeof(float));
                    } else {
                        beauty_h_row(bgra, width, height, computed, masks,
                                     rows + (size_t)slot * w * 4, radius);
                    }
                }
                if (!global_look && !row_active[y])
                    continue;
                int yl = y - radius;
                if (yl < 0) yl = 0;
                int yr = y + radius;
                if (yr >= height) yr = height - 1;
                const float *prev = rows + (size_t)(yl % ring) * w * 4;
                const float *cur = rows + (size_t)(y % ring) * w * 4;
                const float *next = rows + (size_t)(yr % ring) * w * 4;
                uint8_t *row = bgra + (size_t)y * w * 4;
                const float *maskrow = masks + (size_t)y * w;
                for (size_t x = 0; x < w; ++x) {
                    const float mask = maskrow[x];
                    uint8_t *px = row + x * 4;
                    if (mask <= 0.0001f) {
                        if (!global_look)
                            continue;
                        float bl = px[0] * (1.0f / 255.0f);
                        float g = px[1] * (1.0f / 255.0f);
                        float r = px[2] * (1.0f / 255.0f);
                        apply_look(&r, &g, &bl, warmth, saturation, mode);
                        px[0] = (uint8_t)(clampf(bl, 0.0f, 1.0f) * 255.0f + 0.5f);
                        px[1] = (uint8_t)(clampf(g, 0.0f, 1.0f) * 255.0f + 0.5f);
                        px[2] = (uint8_t)(clampf(r, 0.0f, 1.0f) * 255.0f + 0.5f);
                        px[3] = 255;
                        continue;
                    }
                    float hp = prev[x * 4 + 3];
                    float hc = cur[x * 4 + 3];
                    float hn = next[x * 4 + 3];
                    float ws = a * hp + b * hc + a * hn;
                    float inv = ws > 0.001f ? 1.0f / ws : 0.0f;
                    float br = (a * prev[x * 4 + 0] + b * cur[x * 4 + 0] + a * next[x * 4 + 0]) * inv;
                    float bg = (a * prev[x * 4 + 1] + b * cur[x * 4 + 1] + a * next[x * 4 + 1]) * inv;
                    float bb = (a * prev[x * 4 + 2] + b * cur[x * 4 + 2] + a * next[x * 4 + 2]) * inv;
                    float bl = px[0] * (1.0f / 255.0f);
                    float g = px[1] * (1.0f / 255.0f);
                    float r = px[2] * (1.0f / 255.0f);
                    float edge = 1.0f - smoothstepf(0.06f, 0.22f,
                        fabsf(luma(r, g, bl) - luma(br, bg, bb)));
                    float blend = smooth * mask * edge * 0.95f;
                    r += (br - r) * blend;
                    g += (bg - g) * blend;
                    bl += (bb - bl) * blend;
                    // 1 - (1 - r) * (1 - lift) - r == (1 - r) * lift:
                    // r + (1 - r) * lift * 0.90.
                    float lift = 0.35f * whiten * mask * 0.90f;
                    r += (1.0f - r) * lift;
                    g += (1.0f - g) * lift;
                    bl += (1.0f - bl) * lift;
                    float add = rosy * mask * 0.85f;
                    r += 0.10f * add;
                    g += 0.015f * add;
                    bl += 0.035f * add;
                    if (global_look) {
                        apply_look(&r, &g, &bl, warmth, saturation, mode);
                    } else {
                        r = clampf(r, 0.0f, 1.0f);
                        g = clampf(g, 0.0f, 1.0f);
                        bl = clampf(bl, 0.0f, 1.0f);
                    }
                    px[0] = (uint8_t)(bl * 255.0f + 0.5f);
                    px[1] = (uint8_t)(g * 255.0f + 0.5f);
                    px[2] = (uint8_t)(r * 255.0f + 0.5f);
                    px[3] = 255;
                }
            }
        }
    }
    if (!masks) {
        for (size_t y = 0; y < h; ++y) {
            uint8_t *row = bgra + y * w * 4;
            for (size_t x = 0; x < w; ++x) {
                uint8_t *px = row + x * 4;
                float bl = px[0] * (1.0f / 255.0f);
                float g = px[1] * (1.0f / 255.0f);
                float r = px[2] * (1.0f / 255.0f);
                apply_look(&r, &g, &bl, warmth, saturation, mode);
                px[0] = (uint8_t)(clampf(bl, 0.0f, 1.0f) * 255.0f + 0.5f);
                px[1] = (uint8_t)(clampf(g, 0.0f, 1.0f) * 255.0f + 0.5f);
                px[2] = (uint8_t)(clampf(r, 0.0f, 1.0f) * 255.0f + 0.5f);
                px[3] = 255;
            }
        }
    }
}


static _Thread_local uint8_t *shape_src = NULL;
static _Thread_local size_t shape_src_capacity = 0;

static uint8_t *ensure_shape_src(size_t bytes) {
    if (bytes > shape_src_capacity) {
        uint8_t *next = (uint8_t *)realloc(shape_src, bytes);
        if (!next)
            return NULL;
        shape_src = next;
        shape_src_capacity = bytes;
    }
    return shape_src;
}

static inline void sample_bgra(const uint8_t *src, int w, int h, float fx,
                               float fy, uint8_t *out) {
    if (fx < 0.0f) fx = 0.0f;
    if (fy < 0.0f) fy = 0.0f;
    if (fx > (float)(w - 1)) fx = (float)(w - 1);
    if (fy > (float)(h - 1)) fy = (float)(h - 1);
    int x0 = (int)fx, y0 = (int)fy;
    int x1 = x0 + 1 < w ? x0 + 1 : x0;
    int y1 = y0 + 1 < h ? y0 + 1 : y0;
    float tx = fx - (float)x0, ty = fy - (float)y0;
    const uint8_t *p00 = src + ((size_t)y0 * (size_t)w + (size_t)x0) * 4;
    const uint8_t *p10 = src + ((size_t)y0 * (size_t)w + (size_t)x1) * 4;
    const uint8_t *p01 = src + ((size_t)y1 * (size_t)w + (size_t)x0) * 4;
    const uint8_t *p11 = src + ((size_t)y1 * (size_t)w + (size_t)x1) * 4;
    const float w00 = (1.0f - tx) * (1.0f - ty);
    const float w10 = tx * (1.0f - ty);
    const float w01 = (1.0f - tx) * ty;
    const float w11 = tx * ty;
    for (int c = 0; c < 4; ++c) {
        float v = p00[c] * w00 + p10[c] * w10 + p01[c] * w01 + p11[c] * w11;
        out[c] = (uint8_t)(v + 0.5f);
    }
}

/// Clean-room fallback for the system front-camera extended beauty controls.
/// The stock libNvEffectSdkCore.so in this firmware has its human-detection
/// entry points stubbed and its "Beauty" effect only exposes the basic
/// Strength/Whitening/Reddening parameters, so the geometry controls are
/// implemented here from the Haar face box: eye enlargement, slim face,
/// hairline/forehead and jaw shaping, plus matte highlight control.
void dx_beauty_shape_bgra(uint8_t *bgra, int width, int height,
                          int face_x, int face_y, int face_w, int face_h,
                          float eye_size, float face_width, float hairline,
                          float forehead, float jaw, float matte) {
    if (!bgra || width <= 0 || height <= 0)
        return;
    const size_t w = (size_t)width;
    const size_t h = (size_t)height;
    const size_t bytes = w * h * 4;
    const int geometry = (face_w > 2 && face_h > 2) &&
        (eye_size > 0.001f || face_width > 0.001f || hairline > 0.001f ||
         forehead > 0.001f || jaw > 0.001f);
    if (geometry) {
        uint8_t *src = ensure_shape_src(bytes);
        if (!src)
            return;
        memcpy(src, bgra, bytes);
        const float fw = (float)face_w, fh = (float)face_h;
        const float fx = (float)face_x, fy = (float)face_y;
        const float cx = fx + fw * 0.5f;
        const float cy = fy + fh * 0.5f;
        const float left_eye_x = fx + fw * 0.31f;
        const float right_eye_x = fx + fw * 0.69f;
        const float eye_y = fy + fh * 0.38f;
        const float eye_r = fw * 0.16f;
        const float eye_r2 = eye_r * eye_r;
        const int pad_x = (int)(fw * 0.35f) + 2;
        const int pad_y = (int)(fh * 0.25f) + 2;
        int x0 = face_x - pad_x, x1 = face_x + face_w + pad_x;
        int y0 = face_y - pad_y, y1 = face_y + face_h + pad_y;
        if (x0 < 0) x0 = 0;
        if (y0 < 0) y0 = 0;
        if (x1 > width) x1 = width;
        if (y1 > height) y1 = height;
        const float eye_k = 0.22f * eye_size;
        const float slim_k = 0.16f * face_width + 0.06f * jaw;
        const float hair_k = 0.075f * fh * hairline;
        const float fore_k = 0.05f * fh * forehead;
        for (int y = y0; y < y1; ++y) {
            uint8_t *row = bgra + (size_t)y * w * 4;
            const float ty = ((float)y - fy) / fh;
            for (int x = x0; x < x1; ++x) {
                float sx = (float)x;
                float sy = (float)y;
                const float tx = ((float)x - fx) / fw;
                // Slim face / jaw: sample farther from the vertical centre
                // around the cheeks, fading out at the box boundary.
                if (slim_k > 0.0001f && tx > -0.15f && tx < 1.15f &&
                    ty > 0.12f && ty < 1.12f) {
                    const float wx = 1.0f - smoothstepf(0.35f, 0.72f, fabsf(tx - 0.5f));
                    const float wy = smoothstepf(0.08f, 0.30f, ty) * (1.0f - smoothstepf(0.95f, 1.12f, ty));
                    const float lower = 0.55f + 0.45f * smoothstepf(0.55f, 0.92f, ty);
                    const float dx = sx - cx;
                    sx = cx + dx * (1.0f + slim_k * wx * wy * lower);
                }
                // Forehead/hairline vertical shift.
                if (hair_k > 0.0001f || fore_k > 0.0001f) {
                    const float wx = 1.0f - smoothstepf(0.20f, 0.45f, fabsf(tx - 0.5f));
                    const float wy = 1.0f - smoothstepf(0.10f, 0.42f, ty);
                    sy -= (hair_k + fore_k) * wx * wy;
                }
                // Enlarge both eyes with a smooth radial magnifier.
                if (eye_k > 0.0001f) {
                    for (int e = 0; e < 2; ++e) {
                        const float ex = e == 0 ? left_eye_x : right_eye_x;
                        const float dx = sx - ex, dy0 = sy - eye_y;
                        const float d2 = dx * dx + dy0 * dy0;
                        if (d2 < eye_r2) {
                            const float f = 1.0f - smoothstepf(0.0f, 1.0f, sqrtf(d2) / eye_r);
                            const float scale = 1.0f - eye_k * f;
                            sx = ex + dx * scale;
                            sy = eye_y + dy0 * scale;
                        }
                    }
                }
                if (sx != (float)x || sy != (float)y) {
                    uint8_t px[4];
                    sample_bgra(src, width, height, sx, sy, px);
                    memcpy(row + (size_t)x * 4, px, 4);
                }
            }
        }
        (void)cy;
    }
    if (matte > 0.001f) {
        for (size_t y = 0; y < h; ++y) {
            uint8_t *row = bgra + y * w * 4;
            for (size_t x = 0; x < w; ++x) {
                uint8_t *px = row + x * 4;
                const int bi = px[0], gi = px[1], ri = px[2];
                const int yi = (54 * ri + 183 * gi + 19 * bi) >> 8;
                if (!(ri > gi && gi > bi && yi > 8 && bi + 14 < yi))
                    continue;
                float r = ri * (1.0f / 255.0f);
                float g = gi * (1.0f / 255.0f);
                float b = bi * (1.0f / 255.0f);
                float m = skin_mask(r, g, b);
                if (m < 0.0001f)
                    continue;
                float l = luma(r, g, b);
                float spec = smoothstepf(0.58f, 0.90f, l) * m * matte * 0.55f;
                if (spec < 0.0001f)
                    continue;
                // Pull specular highlights toward a matte skin luminance and
                // reduce their chroma instead of blurring edges.
                float target = l - (l - 0.58f) * spec;
                float factor = target / (l > 0.001f ? l : 0.001f);
                r *= factor;
                g *= factor;
                b *= factor;
                float gray = luma(r, g, b);
                r = gray + (r - gray) * (1.0f - spec * 0.35f);
                g = gray + (g - gray) * (1.0f - spec * 0.35f);
                b = gray + (b - gray) * (1.0f - spec * 0.35f);
                px[2] = (uint8_t)(clampf(r, 0.0f, 1.0f) * 255.0f + 0.5f);
                px[1] = (uint8_t)(clampf(g, 0.0f, 1.0f) * 255.0f + 0.5f);
                px[0] = (uint8_t)(clampf(b, 0.0f, 1.0f) * 255.0f + 0.5f);
                px[3] = 255;
            }
        }
    }
}

static void set_err(char *err, size_t err_len, const char *what, const char *detail) {
    if (err && err_len)
        snprintf(err, err_len, "%s: %s", what, detail ? detail : "unknown");
}

static int read_whole_file(const char *path, unsigned char **data, size_t *length,
                           char *err, size_t err_len) {
    FILE *f = fopen(path, "rb");
    if (!f) {
        set_err(err, err_len, "open file", strerror(errno));
        return -1;
    }
    if (fseek(f, 0, SEEK_END) != 0) {
        fclose(f);
        set_err(err, err_len, "seek file", "failed");
        return -1;
    }
    long size = ftell(f);
    if (size <= 0 || size > 256L * 1024 * 1024) {
        fclose(f);
        set_err(err, err_len, "file size", "invalid");
        return -1;
    }
    rewind(f);
    unsigned char *buf = (unsigned char *)malloc((size_t)size);
    if (!buf) {
        fclose(f);
        set_err(err, err_len, "file buffer", "out of memory");
        return -1;
    }
    if (fread(buf, 1, (size_t)size, f) != (size_t)size) {
        free(buf);
        fclose(f);
        set_err(err, err_len, "read file", "short read");
        return -1;
    }
    fclose(f);
    *data = buf;
    *length = (size_t)size;
    return 0;
}

static int write_atomic_file(const char *path, const unsigned char *data,
                             size_t length, char *err, size_t err_len) {
    char tmp_path[4096];
    int n = snprintf(tmp_path, sizeof(tmp_path), "%s.dux.tmp", path);
    if (n <= 0 || (size_t)n >= sizeof(tmp_path)) {
        set_err(err, err_len, "file temp path", "too long");
        return -1;
    }
    FILE *f = fopen(tmp_path, "wb");
    if (!f) {
        set_err(err, err_len, "write file", strerror(errno));
        return -1;
    }
    int ok = fwrite(data, 1, length, f) == length;
    if (fclose(f) != 0)
        ok = 0;
    if (!ok) {
        unlink(tmp_path);
        set_err(err, err_len, "write file", "short write");
        return -1;
    }
    if (rename(tmp_path, path) != 0) {
        unlink(tmp_path);
        set_err(err, err_len, "rename file", strerror(errno));
        return -1;
    }
    return 0;
}

static void bgra_to_nv12_bt709(const unsigned char *bgra, int src_width,
                               int src_height, unsigned char *nv12) {
    int width = src_width & ~1;
    int height = src_height & ~1;
    size_t y_len = (size_t)width * (size_t)height;
    unsigned char *y_plane = nv12;
    unsigned char *uv_plane = nv12 + y_len;
    size_t uv = 0;
    for (int row = 0; row < height; row += 2) {
        const unsigned char *r0 = bgra + (size_t)row * (size_t)src_width * 4;
        const unsigned char *r1 = r0 + (size_t)src_width * 4;
        for (int col = 0; col < width; col += 2) {
            const unsigned char *p00 = r0 + (size_t)col * 4;
            const unsigned char *p01 = p00 + 4;
            const unsigned char *p10 = r1 + (size_t)col * 4;
            const unsigned char *p11 = p10 + 4;
            int b00 = p00[0], g00 = p00[1], r00 = p00[2];
            int b01 = p01[0], g01 = p01[1], r01 = p01[2];
            int b10 = p10[0], g10 = p10[1], r10 = p10[2];
            int b11 = p11[0], g11 = p11[1], r11 = p11[2];
            size_t y = (size_t)row * (size_t)width + (size_t)col;
            y_plane[y] = (unsigned char)(((47 * r00 + 157 * g00 + 16 * b00 + 128) >> 8) + 16);
            y_plane[y + 1] = (unsigned char)(((47 * r01 + 157 * g01 + 16 * b01 + 128) >> 8) + 16);
            y_plane[y + (size_t)width] =
                (unsigned char)(((47 * r10 + 157 * g10 + 16 * b10 + 128) >> 8) + 16);
            y_plane[y + (size_t)width + 1] =
                (unsigned char)(((47 * r11 + 157 * g11 + 16 * b11 + 128) >> 8) + 16);
            int r = (r00 + r01 + r10 + r11 + 2) >> 2;
            int g = (g00 + g01 + g10 + g11 + 2) >> 2;
            int b = (b00 + b01 + b10 + b11 + 2) >> 2;
            int u = ((-26 * r - 86 * g + 112 * b + 128) >> 8) + 128;
            int v = ((112 * r - 102 * g - 10 * b + 128) >> 8) + 128;
            uv_plane[uv++] = (unsigned char)(u < 0 ? 0 : (u > 255 ? 255 : u));
            uv_plane[uv++] = (unsigned char)(v < 0 ? 0 : (v > 255 ? 255 : v));
        }
    }
}

static void nv12_to_bgra_bt709(const unsigned char *nv12, int width, int height,
                               unsigned char *bgra) {
    const unsigned char *y_plane = nv12;
    const unsigned char *uv_plane = nv12 + (size_t)width * (size_t)height;
    int uv_stride = width;
    for (int row = 0; row < height; ++row) {
        for (int col = 0; col < width; ++col) {
            int y = (int)y_plane[(size_t)row * (size_t)width + (size_t)col] - 16;
            int u = (int)uv_plane[(size_t)(row / 2) * (size_t)uv_stride +
                                  (size_t)(col & ~1)] -
                    128;
            int v = (int)uv_plane[(size_t)(row / 2) * (size_t)uv_stride +
                                  (size_t)(col & ~1) + 1] -
                    128;
            float c = y > 0 ? (float)y * 1.164f : 0.0f;
            float r = c + 1.793f * (float)v;
            float g = c - 0.213f * (float)u - 0.533f * (float)v;
            float b = c + 2.112f * (float)u;
            unsigned char *px = bgra + ((size_t)row * (size_t)width + (size_t)col) * 4;
            px[0] = (unsigned char)(b < 0 ? 0 : (b > 255 ? 255 : b));
            px[1] = (unsigned char)(g < 0 ? 0 : (g > 255 ? 255 : g));
            px[2] = (unsigned char)(r < 0 ? 0 : (r > 255 ? 255 : r));
            px[3] = 255;
        }
    }
}

int dx_flip_jpeg_file(const char *path, char *err, size_t err_len) {
    if (!path) {
        set_err(err, err_len, "flip jpeg", "null path");
        return -1;
    }
    unsigned char *jpg = NULL;
    size_t jpg_len = 0;
    if (read_whole_file(path, &jpg, &jpg_len, err, err_len) != 0)
        return -1;
    tjhandle dec = tjInitDecompress();
    tjhandle enc = NULL;
    unsigned char *bgra = NULL;
    unsigned char *out = NULL;
    unsigned long out_size = 0;
    int result = -1;
    int width = 0, height = 0, subsamp = 0, colorspace = 0;
    if (!dec) {
        set_err(err, err_len, "flip jpeg init", tjGetErrorStr());
        goto done;
    }
    if (tjDecompressHeader3(dec, jpg, (unsigned long)jpg_len, &width, &height,
                            &subsamp, &colorspace) != 0) {
        set_err(err, err_len, "flip jpeg header", tjGetErrorStr2(dec));
        goto done;
    }
    if (width < 2 || height < 2 || (long long)width * height > 100000000LL) {
        set_err(err, err_len, "flip jpeg dimensions", "invalid");
        goto done;
    }
    bgra = (unsigned char *)tjAlloc((size_t)width * (size_t)height * 4);
    if (!bgra) {
        set_err(err, err_len, "flip jpeg buffer", "out of memory");
        goto done;
    }
    if (tjDecompress2(dec, jpg, (unsigned long)jpg_len, bgra, width, width * 4,
                      height, TJPF_BGRA, TJFLAG_ACCURATEDCT) != 0) {
        set_err(err, err_len, "flip jpeg decode", tjGetErrorStr2(dec));
        goto done;
    }
    for (int y = 0; y < height; ++y) {
        unsigned char *row = bgra + (size_t)y * (size_t)width * 4;
        for (int x = 0; x < width / 2; ++x) {
            unsigned char *a = row + (size_t)x * 4;
            unsigned char *b = row + (size_t)(width - 1 - x) * 4;
            for (int c = 0; c < 4; ++c) {
                unsigned char t = a[c];
                a[c] = b[c];
                b[c] = t;
            }
        }
    }
    enc = tjInitCompress();
    if (!enc) {
        set_err(err, err_len, "flip jpeg compress init", tjGetErrorStr());
        goto done;
    }
    if (tjCompress2(enc, bgra, width, width * 4, height, TJPF_BGRA, &out,
                    &out_size, TJSAMP_420, 95, TJFLAG_ACCURATEDCT) != 0) {
        set_err(err, err_len, "flip jpeg encode", tjGetErrorStr2(enc));
        goto done;
    }
    if (write_atomic_file(path, out, (size_t)out_size, err, err_len) != 0)
        goto done;
    result = 0;

done:
    if (out)
        tjFree(out);
    if (enc)
        tjDestroy(enc);
    if (dec)
        tjDestroy(dec);
    if (bgra)
        tjFree(bgra);
    free(jpg);
    return result;
}

int dx_jpeg_to_nv12_file(const char *src_path, const char *dst_path,
                         int *out_width, int *out_height, char *err,
                         size_t err_len) {
    if (!src_path || !dst_path || !out_width || !out_height) {
        set_err(err, err_len, "jpeg to nv12", "null argument");
        return -1;
    }
    unsigned char *jpg = NULL;
    size_t jpg_len = 0;
    if (read_whole_file(src_path, &jpg, &jpg_len, err, err_len) != 0)
        return -1;
    int result = -1;
    tjhandle dec = tjInitDecompress();
    unsigned char *bgra = NULL;
    unsigned char *nv12 = NULL;
    if (!dec) {
        set_err(err, err_len, "turbojpeg init", tjGetErrorStr());
        goto done;
    }
    int width = 0, height = 0, subsamp = 0, colorspace = 0;
    if (tjDecompressHeader3(dec, jpg, (unsigned long)jpg_len, &width, &height,
                            &subsamp, &colorspace) != 0) {
        set_err(err, err_len, "jpeg header", tjGetErrorStr2(dec));
        goto done;
    }
    if (width < 2 || height < 2 || (long long)width * height > 100000000LL) {
        set_err(err, err_len, "jpeg dimensions", "invalid");
        goto done;
    }
    bgra = (unsigned char *)tjAlloc((size_t)width * (size_t)height * 4);
    if (!bgra) {
        set_err(err, err_len, "jpeg buffer", "out of memory");
        goto done;
    }
    if (tjDecompress2(dec, jpg, (unsigned long)jpg_len, bgra, width, width * 4,
                      height, TJPF_BGRA, TJFLAG_ACCURATEDCT) != 0) {
        set_err(err, err_len, "jpeg decode", tjGetErrorStr2(dec));
        goto done;
    }
    int even_width = width & ~1;
    int even_height = height & ~1;
    size_t nv12_len =
        (size_t)even_width * (size_t)even_height * 3 / 2;
    nv12 = (unsigned char *)malloc(nv12_len);
    if (!nv12) {
        set_err(err, err_len, "nv12 buffer", "out of memory");
        goto done;
    }
    bgra_to_nv12_bt709(bgra, width, height, nv12);
    if (write_atomic_file(dst_path, nv12, nv12_len, err, err_len) != 0)
        goto done;
    *out_width = even_width;
    *out_height = even_height;
    result = 0;

done:
    if (nv12)
        free(nv12);
    if (bgra)
        tjFree(bgra);
    if (dec)
        tjDestroy(dec);
    free(jpg);
    return result;
}

static int hw_jpeg_ioctl(int fd, unsigned long req, void *arg) {
    int rc;
    do {
        rc = ioctl(fd, req, arg);
    } while (rc < 0 && errno == EINTR);
    return rc;
}

static int hw_jpeg_find_device(char *path, size_t path_len) {
    static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
    static char cached[64];
    static int scanned; /* 0 = unknown, 1 = found, -1 = absent */
    const char *override = getenv("DUXCAMERA_HW_JPEG_DEVICE");

    if (override && override[0]) {
        if (strlen(override) >= path_len)
            return -1;
        strcpy(path, override);
        return 0;
    }

    pthread_mutex_lock(&lock);
    if (!scanned) {
        for (int i = 0; i < 96; ++i) {
            char candidate[32];
            snprintf(candidate, sizeof(candidate), "/dev/video%d", i);
            int fd = open(candidate, O_RDWR | O_NONBLOCK | O_CLOEXEC);
            if (fd < 0)
                continue;
            struct v4l2_capability cap;
            memset(&cap, 0, sizeof(cap));
            if (hw_jpeg_ioctl(fd, VIDIOC_QUERYCAP, &cap) == 0 &&
                strcmp((char *)cap.driver, "qcom-jpeg-enc") == 0) {
                snprintf(cached, sizeof(cached), "%s", candidate);
                close(fd);
                scanned = 1;
                break;
            }
            close(fd);
        }
        if (!scanned)
            scanned = -1;
    }
    if (scanned > 0 && strlen(cached) < path_len)
        strcpy(path, cached);
    pthread_mutex_unlock(&lock);
    return scanned > 0 ? 0 : -1;
}

/*
 * Encode one NV12/NV21 frame with the SM8750 hardware JPEG v420 M2M engine
 * (/dev/videoN "qcom-jpeg-enc"). Returns 0 on success, -1 when the device or
 * this geometry is unavailable so the caller can fall back to libjpeg-turbo.
 */
static int hw_jpeg_encode(const unsigned char *src, size_t src_len,
                          int width, int height, unsigned int fourcc,
                          int quality, unsigned char **out,
                          size_t *out_len) {
    const char *toggle = getenv("DUXCAMERA_HW_JPEG");
    if (toggle && strcmp(toggle, "0") == 0)
        return -1;
    if (!src || !out || !out_len || width < 256 || height < 256 ||
        width > 8192 || height > 8192 || (width % 16) != 0 ||
        (height % 16) != 0)
        return -1;
    size_t need = (size_t)width * (size_t)height * 3 / 2;
    if (src_len < need)
        return -1;

    char dev[64];
    if (hw_jpeg_find_device(dev, sizeof(dev)) != 0)
        return -1;
    int fd = open(dev, O_RDWR | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0)
        return -1;

    int result = -1;
    int streaming_out = 0, streaming_cap = 0;
    void *ymap = MAP_FAILED, *uvmap = MAP_FAILED, *cmap = MAP_FAILED;
    size_t ylen = 0, uvlen = 0, clen = 0;
    struct v4l2_format of, cf;
    struct v4l2_requestbuffers rq;
    struct v4l2_plane op[2], cp[1];
    struct v4l2_buffer ob, cb;
    unsigned char *jpg = NULL;

    int q = quality < 1 ? 1 : (quality > 100 ? 100 : quality);
    struct v4l2_control ctl = {
        .id = V4L2_CID_JPEG_COMPRESSION_QUALITY,
        .value = q,
    };
    if (hw_jpeg_ioctl(fd, VIDIOC_S_CTRL, &ctl) != 0)
        goto cleanup;

    memset(&of, 0, sizeof(of));
    of.type = V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE;
    of.fmt.pix_mp.width = (unsigned int)width;
    of.fmt.pix_mp.height = (unsigned int)height;
    of.fmt.pix_mp.pixelformat = fourcc;
    of.fmt.pix_mp.num_planes = 2;
    if (hw_jpeg_ioctl(fd, VIDIOC_S_FMT, &of) != 0)
        goto cleanup;
    if (of.fmt.pix_mp.width != (unsigned int)width ||
        of.fmt.pix_mp.height != (unsigned int)height ||
        of.fmt.pix_mp.num_planes < 2)
        goto cleanup;
    unsigned int ybpl = of.fmt.pix_mp.plane_fmt[0].bytesperline;
    unsigned int uvbpl = of.fmt.pix_mp.plane_fmt[1].bytesperline;
    if (ybpl < (unsigned int)width || uvbpl < (unsigned int)width)
        goto cleanup;

    memset(&cf, 0, sizeof(cf));
    cf.type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
    cf.fmt.pix_mp.width = (unsigned int)width;
    cf.fmt.pix_mp.height = (unsigned int)height;
    cf.fmt.pix_mp.pixelformat = V4L2_PIX_FMT_JPEG;
    cf.fmt.pix_mp.num_planes = 1;
    if (hw_jpeg_ioctl(fd, VIDIOC_S_FMT, &cf) != 0)
        goto cleanup;

    memset(&rq, 0, sizeof(rq));
    rq.count = 1;
    rq.memory = V4L2_MEMORY_MMAP;
    rq.type = V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE;
    if (hw_jpeg_ioctl(fd, VIDIOC_REQBUFS, &rq) != 0)
        goto cleanup;
    memset(&rq, 0, sizeof(rq));
    rq.count = 1;
    rq.memory = V4L2_MEMORY_MMAP;
    rq.type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
    if (hw_jpeg_ioctl(fd, VIDIOC_REQBUFS, &rq) != 0)
        goto cleanup;

    memset(op, 0, sizeof(op));
    memset(&ob, 0, sizeof(ob));
    ob.type = V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE;
    ob.memory = V4L2_MEMORY_MMAP;
    ob.index = 0;
    ob.m.planes = op;
    ob.length = 2;
    if (hw_jpeg_ioctl(fd, VIDIOC_QUERYBUF, &ob) != 0)
        goto cleanup;

    memset(cp, 0, sizeof(cp));
    memset(&cb, 0, sizeof(cb));
    cb.type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
    cb.memory = V4L2_MEMORY_MMAP;
    cb.index = 0;
    cb.m.planes = cp;
    cb.length = 1;
    if (hw_jpeg_ioctl(fd, VIDIOC_QUERYBUF, &cb) != 0)
        goto cleanup;

    ylen = op[0].length;
    uvlen = op[1].length;
    clen = cp[0].length;
    if (ylen < (size_t)ybpl * (size_t)height ||
        uvlen < (size_t)uvbpl * (size_t)(height / 2) || clen < 4)
        goto cleanup;
    ymap = mmap(NULL, ylen, PROT_READ | PROT_WRITE, MAP_SHARED, fd,
                op[0].m.mem_offset);
    uvmap = mmap(NULL, uvlen, PROT_READ | PROT_WRITE, MAP_SHARED, fd,
                 op[1].m.mem_offset);
    cmap = mmap(NULL, clen, PROT_READ | PROT_WRITE, MAP_SHARED, fd,
                cp[0].m.mem_offset);
    if (ymap == MAP_FAILED || uvmap == MAP_FAILED || cmap == MAP_FAILED)
        goto cleanup;

    /*
     * Our NV12/NV21 buffers carry limited-range BT.601 camera/JPEG YCbCr
     * (Y 16..235, chroma 16..240), while the hardware JPEG engine embeds
     * the supplied Y/Cb/Cr bytes directly into a full-range JFIF stream.
     * Expand through LUTs while copying into the MMAP planes so decoded
     * colours match the libjpeg-turbo fallback path.
     */
    unsigned char y_lut[256], c_lut[256];
    for (int i = 0; i < 256; ++i) {
        int yn = (i - 16) * 255;
        int y = yn >= 0 ? (yn + 109) / 219 : (yn - 109) / 219;
        y_lut[i] = (unsigned char)(y < 0 ? 0 : (y > 255 ? 255 : y));
        int cn = (i - 128) * 255;
        int c = 128 + (cn >= 0 ? (cn + 112) / 224 : (cn - 112) / 224);
        c_lut[i] = (unsigned char)(c < 0 ? 0 : (c > 255 ? 255 : c));
    }
    const unsigned char *src_y = src;
    const unsigned char *src_uv = src + (size_t)width * (size_t)height;
    for (int row = 0; row < height; ++row) {
        unsigned char *dst = (unsigned char *)ymap + (size_t)row * ybpl;
        const unsigned char *in = src_y + (size_t)row * (size_t)width;
        for (int col = 0; col < width; ++col)
            dst[col] = y_lut[in[col]];
    }
    for (int row = 0; row < height / 2; ++row) {
        unsigned char *dst = (unsigned char *)uvmap + (size_t)row * uvbpl;
        const unsigned char *in = src_uv + (size_t)row * (size_t)width;
        for (int col = 0; col < width; ++col)
            dst[col] = c_lut[in[col]];
    }

    int type = V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE;
    if (hw_jpeg_ioctl(fd, VIDIOC_STREAMON, &type) != 0)
        goto cleanup;
    streaming_out = 1;
    type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
    if (hw_jpeg_ioctl(fd, VIDIOC_STREAMON, &type) != 0)
        goto cleanup;
    streaming_cap = 1;

    memset(op, 0, sizeof(op));
    op[0].bytesused = of.fmt.pix_mp.plane_fmt[0].sizeimage;
    op[0].length = ylen;
    op[1].bytesused = of.fmt.pix_mp.plane_fmt[1].sizeimage;
    op[1].length = uvlen;
    memset(&ob, 0, sizeof(ob));
    ob.type = V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE;
    ob.memory = V4L2_MEMORY_MMAP;
    ob.index = 0;
    ob.m.planes = op;
    ob.length = 2;
    memset(cp, 0, sizeof(cp));
    cp[0].length = clen;
    memset(&cb, 0, sizeof(cb));
    cb.type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
    cb.memory = V4L2_MEMORY_MMAP;
    cb.index = 0;
    cb.m.planes = cp;
    cb.length = 1;
    if (hw_jpeg_ioctl(fd, VIDIOC_QBUF, &cb) != 0 ||
        hw_jpeg_ioctl(fd, VIDIOC_QBUF, &ob) != 0)
        goto cleanup;

    struct pollfd pfd = {
        .fd = fd,
        .events = POLLIN | POLLERR,
    };
    if (poll(&pfd, 1, 3000) <= 0)
        goto cleanup;
    if (hw_jpeg_ioctl(fd, VIDIOC_DQBUF, &cb) != 0 ||
        hw_jpeg_ioctl(fd, VIDIOC_DQBUF, &ob) != 0)
        goto cleanup;
    size_t used = cp[0].bytesused;
    if (used < 4 || used > clen)
        goto cleanup;
    const unsigned char *bytes = (const unsigned char *)cmap;
    if (bytes[0] != 0xff || bytes[1] != 0xd8 ||
        bytes[used - 2] != 0xff || bytes[used - 1] != 0xd9)
        goto cleanup;
    jpg = (unsigned char *)malloc(used);
    if (!jpg)
        goto cleanup;
    memcpy(jpg, bytes, used);
    *out = jpg;
    *out_len = used;
    jpg = NULL;
    result = 0;

cleanup:
    if (streaming_out) {
        int t = V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE;
        hw_jpeg_ioctl(fd, VIDIOC_STREAMOFF, &t);
    }
    if (streaming_cap) {
        int t = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
        hw_jpeg_ioctl(fd, VIDIOC_STREAMOFF, &t);
    }
    if (ymap != MAP_FAILED)
        munmap(ymap, ylen);
    if (uvmap != MAP_FAILED)
        munmap(uvmap, uvlen);
    if (cmap != MAP_FAILED)
        munmap(cmap, clen);
    if (jpg)
        free(jpg);
    close(fd);
    return result;
}

int dx_nv12_to_jpeg_file(const char *src_path, int width, int height,
                         const char *dst_path, int quality, char *err,
                         size_t err_len) {
    if (!src_path || !dst_path || width < 2 || height < 2) {
        set_err(err, err_len, "nv12 to jpeg", "invalid argument");
        return -1;
    }
    width &= ~1;
    height &= ~1;
    unsigned char *nv12 = NULL;
    size_t nv12_len = 0;
    if (read_whole_file(src_path, &nv12, &nv12_len, err, err_len) != 0)
        return -1;
    size_t need = (size_t)width * (size_t)height * 3 / 2;
    if (nv12_len < need) {
        free(nv12);
        set_err(err, err_len, "nv12 size", "truncated");
        return -1;
    }
    {
        unsigned char *hw = NULL;
        size_t hw_len = 0;
        if (hw_jpeg_encode(nv12, need, width, height, V4L2_PIX_FMT_NV12M,
                           quality, &hw, &hw_len) == 0) {
            int wr = write_atomic_file(dst_path, hw, hw_len, err, err_len);
            free(hw);
            free(nv12);
            return wr;
        }
    }
    unsigned char *bgra = (unsigned char *)tjAlloc((size_t)width * (size_t)height * 4);
    if (!bgra) {
        free(nv12);
        set_err(err, err_len, "jpeg buffer", "out of memory");
        return -1;
    }
    nv12_to_bgra_bt709(nv12, width, height, bgra);
    tjhandle enc = tjInitCompress();
    if (!enc) {
        tjFree(bgra);
        free(nv12);
        set_err(err, err_len, "turbojpeg compress init", tjGetErrorStr());
        return -1;
    }
    unsigned char *out = NULL;
    unsigned long out_size = 0;
    int result = -1;
    int q = quality < 1 ? 1 : (quality > 100 ? 100 : quality);
    if (tjCompress2(enc, bgra, width, width * 4, height, TJPF_BGRA, &out,
                    &out_size, TJSAMP_420, q, TJFLAG_ACCURATEDCT) != 0) {
        set_err(err, err_len, "jpeg encode", tjGetErrorStr2(enc));
        goto done;
    }
    if (write_atomic_file(dst_path, out, (size_t)out_size, err, err_len) != 0)
        goto done;
    result = 0;

done:
    if (out)
        tjFree(out);
    tjDestroy(enc);
    tjFree(bgra);
    free(nv12);
    return result;
}

static void bgra_to_nv21_bt601(const unsigned char *bgra, int src_width,
                               int src_height, unsigned char *nv21) {
    int width = src_width & ~1;
    int height = src_height & ~1;
    size_t y_len = (size_t)width * (size_t)height;
    unsigned char *y_plane = nv21;
    unsigned char *vu_plane = nv21 + y_len;
    size_t vu = 0;
    for (int row = 0; row < height; row += 2) {
        const unsigned char *r0 = bgra + (size_t)row * (size_t)src_width * 4;
        const unsigned char *r1 = r0 + (size_t)src_width * 4;
        for (int col = 0; col < width; col += 2) {
            const unsigned char *p00 = r0 + (size_t)col * 4;
            const unsigned char *p01 = p00 + 4;
            const unsigned char *p10 = r1 + (size_t)col * 4;
            const unsigned char *p11 = p10 + 4;
            int b00 = p00[0], g00 = p00[1], r00 = p00[2];
            int b01 = p01[0], g01 = p01[1], r01 = p01[2];
            int b10 = p10[0], g10 = p10[1], r10 = p10[2];
            int b11 = p11[0], g11 = p11[1], r11 = p11[2];
            size_t y = (size_t)row * (size_t)width + (size_t)col;
            y_plane[y] = (unsigned char)(((66 * r00 + 129 * g00 + 25 * b00 + 128) >> 8) + 16);
            y_plane[y + 1] = (unsigned char)(((66 * r01 + 129 * g01 + 25 * b01 + 128) >> 8) + 16);
            y_plane[y + (size_t)width] =
                (unsigned char)(((66 * r10 + 129 * g10 + 25 * b10 + 128) >> 8) + 16);
            y_plane[y + (size_t)width + 1] =
                (unsigned char)(((66 * r11 + 129 * g11 + 25 * b11 + 128) >> 8) + 16);
            int r = (r00 + r01 + r10 + r11 + 2) >> 2;
            int g = (g00 + g01 + g10 + g11 + 2) >> 2;
            int b = (b00 + b01 + b10 + b11 + 2) >> 2;
            int u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
            int v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
            /* NV21 order is V then U. */
            vu_plane[vu++] = (unsigned char)(v < 0 ? 0 : (v > 255 ? 255 : v));
            vu_plane[vu++] = (unsigned char)(u < 0 ? 0 : (u > 255 ? 255 : u));
        }
    }
}

static void nv21_to_bgra_bt601(const unsigned char *nv21, int width, int height,
                               unsigned char *bgra) {
    const unsigned char *y_plane = nv21;
    const unsigned char *vu_plane = nv21 + (size_t)width * (size_t)height;
    int vu_stride = width;
    for (int row = 0; row < height; ++row) {
        for (int col = 0; col < width; ++col) {
            int y = (int)y_plane[(size_t)row * (size_t)width + (size_t)col] - 16;
            int v = (int)vu_plane[(size_t)(row / 2) * (size_t)vu_stride +
                                  (size_t)(col & ~1)] - 128;
            int u = (int)vu_plane[(size_t)(row / 2) * (size_t)vu_stride +
                                  (size_t)(col & ~1) + 1] - 128;
            int c = y * 298;
            int r = (c + 409 * v + 128) >> 8;
            int g = (c - 100 * u - 208 * v + 128) >> 8;
            int b = (c + 516 * u + 128) >> 8;
            unsigned char *px = bgra + ((size_t)row * (size_t)width + (size_t)col) * 4;
            px[0] = (unsigned char)(b < 0 ? 0 : (b > 255 ? 255 : b));
            px[1] = (unsigned char)(g < 0 ? 0 : (g > 255 ? 255 : g));
            px[2] = (unsigned char)(r < 0 ? 0 : (r > 255 ? 255 : r));
            px[3] = 255;
        }
    }
}

int dx_jpeg_to_nv21_file(const char *src_path, const char *dst_path,
                         int *out_width, int *out_height, char *err,
                         size_t err_len) {
    if (!src_path || !dst_path || !out_width || !out_height) {
        set_err(err, err_len, "jpeg to nv21", "null argument");
        return -1;
    }
    unsigned char *jpg = NULL;
    size_t jpg_len = 0;
    if (read_whole_file(src_path, &jpg, &jpg_len, err, err_len) != 0)
        return -1;
    int result = -1;
    tjhandle dec = tjInitDecompress();
    unsigned char *bgra = NULL;
    unsigned char *nv21 = NULL;
    if (!dec) {
        set_err(err, err_len, "turbojpeg init", tjGetErrorStr());
        goto done;
    }
    int width = 0, height = 0, subsamp = 0, colorspace = 0;
    if (tjDecompressHeader3(dec, jpg, (unsigned long)jpg_len, &width, &height,
                            &subsamp, &colorspace) != 0) {
        set_err(err, err_len, "jpeg header", tjGetErrorStr2(dec));
        goto done;
    }
    if (width < 2 || height < 2 || (long long)width * height > 100000000LL) {
        set_err(err, err_len, "jpeg dimensions", "invalid");
        goto done;
    }
    bgra = (unsigned char *)tjAlloc((size_t)width * (size_t)height * 4);
    if (!bgra) {
        set_err(err, err_len, "jpeg buffer", "out of memory");
        goto done;
    }
    if (tjDecompress2(dec, jpg, (unsigned long)jpg_len, bgra, width, width * 4,
                      height, TJPF_BGRA, TJFLAG_ACCURATEDCT) != 0) {
        set_err(err, err_len, "jpeg decode", tjGetErrorStr2(dec));
        goto done;
    }
    int even_width = width & ~1;
    int even_height = height & ~1;
    size_t nv21_len = (size_t)even_width * (size_t)even_height * 3 / 2;
    nv21 = (unsigned char *)malloc(nv21_len);
    if (!nv21) {
        set_err(err, err_len, "nv21 buffer", "out of memory");
        goto done;
    }
    bgra_to_nv21_bt601(bgra, width, height, nv21);
    if (write_atomic_file(dst_path, nv21, nv21_len, err, err_len) != 0)
        goto done;
    *out_width = even_width;
    *out_height = even_height;
    result = 0;
done:
    if (nv21) free(nv21);
    if (bgra) tjFree(bgra);
    if (dec) tjDestroy(dec);
    free(jpg);
    return result;
}

int dx_nv21_to_jpeg_file(const char *src_path, int width, int height,
                         const char *dst_path, int quality, char *err,
                         size_t err_len) {
    if (!src_path || !dst_path || width < 2 || height < 2) {
        set_err(err, err_len, "nv21 to jpeg", "invalid argument");
        return -1;
    }
    width &= ~1;
    height &= ~1;
    unsigned char *nv21 = NULL;
    size_t nv21_len = 0;
    if (read_whole_file(src_path, &nv21, &nv21_len, err, err_len) != 0)
        return -1;
    size_t need = (size_t)width * (size_t)height * 3 / 2;
    if (nv21_len < need) {
        free(nv21);
        set_err(err, err_len, "nv21 size", "truncated");
        return -1;
    }
    {
        unsigned char *hw = NULL;
        size_t hw_len = 0;
        if (hw_jpeg_encode(nv21, need, width, height, V4L2_PIX_FMT_NV21M,
                           quality, &hw, &hw_len) == 0) {
            int wr = write_atomic_file(dst_path, hw, hw_len, err, err_len);
            free(hw);
            free(nv21);
            return wr;
        }
    }
    unsigned char *bgra = (unsigned char *)tjAlloc((size_t)width * (size_t)height * 4);
    if (!bgra) {
        free(nv21);
        set_err(err, err_len, "jpeg buffer", "out of memory");
        return -1;
    }
    nv21_to_bgra_bt601(nv21, width, height, bgra);
    tjhandle enc = tjInitCompress();
    if (!enc) {
        tjFree(bgra);
        free(nv21);
        set_err(err, err_len, "turbojpeg compress init", tjGetErrorStr());
        return -1;
    }
    unsigned char *out = NULL;
    unsigned long out_size = 0;
    int result = -1;
    int q = quality < 1 ? 1 : (quality > 100 ? 100 : quality);
    if (tjCompress2(enc, bgra, width, width * 4, height, TJPF_BGRA, &out,
                    &out_size, TJSAMP_420, q, TJFLAG_ACCURATEDCT) != 0) {
        set_err(err, err_len, "jpeg encode", tjGetErrorStr2(enc));
        goto done;
    }
    if (write_atomic_file(dst_path, out, (size_t)out_size, err, err_len) != 0)
        goto done;
    result = 0;
done:
    if (out) tjFree(out);
    tjDestroy(enc);
    tjFree(bgra);
    free(nv21);
    return result;
}

void dx_free_buffer(void *ptr) {
    if (ptr)
        free(ptr);
}

int dx_jpeg_to_nv21_mem(const unsigned char *jpg, size_t jpg_len,
                        unsigned char **out_nv21, size_t *out_len,
                        int *out_width, int *out_height, char *err,
                        size_t err_len) {
    if (!jpg || jpg_len == 0 || !out_nv21 || !out_len || !out_width ||
        !out_height) {
        set_err(err, err_len, "jpeg to nv21 mem", "null argument");
        return -1;
    }
    *out_nv21 = NULL;
    *out_len = 0;
    *out_width = 0;
    *out_height = 0;
    int result = -1;
    tjhandle dec = tjInitDecompress();
    unsigned char *bgra = NULL;
    unsigned char *nv21 = NULL;
    if (!dec) {
        set_err(err, err_len, "turbojpeg init", tjGetErrorStr());
        goto done;
    }
    int width = 0, height = 0, subsamp = 0, colorspace = 0;
    if (tjDecompressHeader3(dec, jpg, (unsigned long)jpg_len, &width, &height,
                            &subsamp, &colorspace) != 0) {
        set_err(err, err_len, "jpeg header", tjGetErrorStr2(dec));
        goto done;
    }
    if (width < 2 || height < 2 || (long long)width * height > 100000000LL) {
        set_err(err, err_len, "jpeg dimensions", "invalid");
        goto done;
    }
    bgra = (unsigned char *)tjAlloc((size_t)width * (size_t)height * 4);
    if (!bgra) {
        set_err(err, err_len, "jpeg buffer", "out of memory");
        goto done;
    }
    if (tjDecompress2(dec, jpg, (unsigned long)jpg_len, bgra, width, width * 4,
                      height, TJPF_BGRA, TJFLAG_ACCURATEDCT) != 0) {
        set_err(err, err_len, "jpeg decode", tjGetErrorStr2(dec));
        goto done;
    }
    int even_width = width & ~1;
    int even_height = height & ~1;
    size_t nv21_len = (size_t)even_width * (size_t)even_height * 3 / 2;
    nv21 = (unsigned char *)malloc(nv21_len);
    if (!nv21) {
        set_err(err, err_len, "nv21 buffer", "out of memory");
        goto done;
    }
    bgra_to_nv21_bt601(bgra, width, height, nv21);
    *out_nv21 = nv21;
    *out_len = nv21_len;
    *out_width = even_width;
    *out_height = even_height;
    nv21 = NULL;
    result = 0;
done:
    if (nv21)
        free(nv21);
    if (bgra)
        tjFree(bgra);
    if (dec)
        tjDestroy(dec);
    return result;
}

int dx_nv21_to_jpeg_mem(const unsigned char *nv21, size_t nv21_len, int width,
                        int height, int quality, unsigned char **out_jpeg,
                        size_t *out_len, char *err, size_t err_len) {
    if (!nv21 || !out_jpeg || !out_len || width < 2 || height < 2) {
        set_err(err, err_len, "nv21 to jpeg mem", "invalid argument");
        return -1;
    }
    *out_jpeg = NULL;
    *out_len = 0;
    width &= ~1;
    height &= ~1;
    size_t need = (size_t)width * (size_t)height * 3 / 2;
    if (nv21_len < need) {
        set_err(err, err_len, "nv21 size", "truncated");
        return -1;
    }
    {
        unsigned char *hw = NULL;
        size_t hw_len = 0;
        if (hw_jpeg_encode(nv21, need, width, height, V4L2_PIX_FMT_NV21M,
                           quality, &hw, &hw_len) == 0) {
            *out_jpeg = hw;
            *out_len = hw_len;
            return 0;
        }
    }
    int result = -1;
    unsigned char *bgra = NULL;
    unsigned char *out = NULL;
    tjhandle enc = tjInitCompress();
    if (!enc) {
        set_err(err, err_len, "turbojpeg compress init", tjGetErrorStr());
        return -1;
    }
    bgra = (unsigned char *)tjAlloc((size_t)width * (size_t)height * 4);
    if (!bgra) {
        set_err(err, err_len, "jpeg buffer", "out of memory");
        goto done;
    }
    nv21_to_bgra_bt601(nv21, width, height, bgra);
    unsigned char *tj_out = NULL;
    unsigned long tj_size = 0;
    int q = quality < 1 ? 1 : (quality > 100 ? 100 : quality);
    if (tjCompress2(enc, bgra, width, width * 4, height, TJPF_BGRA, &tj_out,
                    &tj_size, TJSAMP_420, q, TJFLAG_ACCURATEDCT) != 0) {
        set_err(err, err_len, "jpeg encode", tjGetErrorStr2(enc));
        goto done;
    }
    out = (unsigned char *)malloc((size_t)tj_size);
    if (out) {
        memcpy(out, tj_out, (size_t)tj_size);
        *out_jpeg = out;
        *out_len = (size_t)tj_size;
        out = NULL;
        result = 0;
    } else {
        set_err(err, err_len, "jpeg out buffer", "out of memory");
    }
    if (tj_out)
        tjFree(tj_out);
done:
    if (out)
        free(out);
    if (bgra)
        tjFree(bgra);
    if (enc)
        tjDestroy(enc);
    return result;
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
