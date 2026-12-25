/*
 * Minimal V4L2 stateful M2M hardware encoder for the Y900 Iris encoder.
 *
 * Verified device: Iris Encoder (`qcom-iris-encoder`, iris_driver), NV12 MPLANE
 * input -> H264/HEVC MPLANE output. This uses the kernel's stateful encoder
 * interface directly so the camera does not spawn ffmpeg or GStreamer and does
 * not allocate a software encoder.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/videodev2.h>
#include <poll.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <unistd.h>

#define MAX_BUFS 8
#define NUM_BUFS 4

typedef void (*dx_packet_cb)(void *ctx, const uint8_t *data, size_t len);

struct dx_buf {
    void *addr;
    size_t length;
};

struct dx_enc;
void dx_enc_close(struct dx_enc *e);

struct dx_enc {
    int fd;
    int width;
    int height;
    int fps;
    int codec; /* 0 = H264, 1 = HEVC */
    int out_on;
    int cap_on;
    unsigned int n_out;
    unsigned int n_cap;
    struct dx_buf out[MAX_BUFS];
    struct dx_buf cap[MAX_BUFS];
    int out_busy[MAX_BUFS];
    unsigned int out_size;
    unsigned int enc_width;
    unsigned int enc_height;
    unsigned int stride;
    int last_cap_flags;
};

static void set_err(char *err, size_t errlen, const char *fmt, ...) {
    if (!err || !errlen)
        return;
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(err, errlen, fmt, ap);
    va_end(ap);
}

static int xioctl(int fd, unsigned long cmd, void *arg) {
    int ret;
    do {
        ret = ioctl(fd, cmd, arg);
    } while (ret < 0 && errno == EINTR);
    return ret;
}

static int set_control(int fd, uint32_t id, int32_t value, int required,
                       char *err, size_t errlen) {
    struct v4l2_control ctl;
    memset(&ctl, 0, sizeof(ctl));
    ctl.id = id;
    ctl.value = value;
    if (xioctl(fd, VIDIOC_S_CTRL, &ctl) < 0) {
        if (required) {
            set_err(err, errlen, "S_CTRL %#x=%d: %s", id, value, strerror(errno));
            return -1;
        }
        return 0;
    }
    return 0;
}

static int set_frame_interval(int fd, unsigned int type, int fps,
                              char *err, size_t errlen) {
    struct v4l2_streamparm parm;
    memset(&parm, 0, sizeof(parm));
    parm.type = type;
    parm.parm.output.timeperframe.numerator = 1;
    parm.parm.output.timeperframe.denominator = (unsigned int)fps;
    parm.parm.output.capability = V4L2_CAP_TIMEPERFRAME;
    if (xioctl(fd, VIDIOC_S_PARM, &parm) < 0) {
        set_err(err, errlen, "S_PARM type=%u: %s", type, strerror(errno));
        return -1;
    }
    return 0;
}

static int queue_capture(struct dx_enc *e, unsigned int index,
                         char *err, size_t errlen) {
    struct v4l2_plane planes[1];
    struct v4l2_buffer buf;
    memset(planes, 0, sizeof(planes));
    memset(&buf, 0, sizeof(buf));
    buf.type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
    buf.memory = V4L2_MEMORY_MMAP;
    buf.index = index;
    buf.length = 1;
    buf.m.planes = planes;
    planes[0].length = e->cap[index].length;
    if (xioctl(e->fd, VIDIOC_QBUF, &buf) < 0) {
        set_err(err, errlen, "QBUF capture %u: %s", index, strerror(errno));
        return -1;
    }
    return 0;
}

static int drain_capture(struct dx_enc *e, dx_packet_cb cb, void *ctx,
                         int *produced, char *err, size_t errlen) {
    for (;;) {
        struct v4l2_plane planes[1];
        struct v4l2_buffer buf;
        memset(planes, 0, sizeof(planes));
        memset(&buf, 0, sizeof(buf));
        buf.type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
        buf.memory = V4L2_MEMORY_MMAP;
        buf.length = 1;
        buf.m.planes = planes;
        if (xioctl(e->fd, VIDIOC_DQBUF, &buf) < 0) {
            if (errno == EAGAIN)
                return 0;
            set_err(err, errlen, "DQBUF capture: %s", strerror(errno));
            return -1;
        }
        if (buf.index >= e->n_cap) {
            set_err(err, errlen, "capture index %u out of range", buf.index);
            return -1;
        }
        e->last_cap_flags = (int)buf.flags;
        if (!(buf.flags & V4L2_BUF_FLAG_ERROR)) {
            size_t offset = planes[0].data_offset;
            size_t used = planes[0].bytesused;
            if (used > offset && used <= e->cap[buf.index].length) {
                if (cb)
                    cb(ctx, (const uint8_t *)e->cap[buf.index].addr + offset,
                       used - offset);
                if (produced)
                    (*produced)++;
            }
        }
        if (queue_capture(e, buf.index, err, errlen) < 0)
            return -1;
    }
}

static void reclaim_output(struct dx_enc *e) {
    for (;;) {
        struct v4l2_plane planes[1];
        struct v4l2_buffer buf;
        memset(planes, 0, sizeof(planes));
        memset(&buf, 0, sizeof(buf));
        buf.type = V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE;
        buf.memory = V4L2_MEMORY_MMAP;
        buf.length = 1;
        buf.m.planes = planes;
        if (xioctl(e->fd, VIDIOC_DQBUF, &buf) < 0)
            break;
        if (buf.index < e->n_out)
            e->out_busy[buf.index] = 0;
    }
}

struct dx_enc *dx_enc_open(const char *device, int width, int height, int codec,
                           int fps, int bitrate, int gop,
                           char *err, size_t errlen) {
    if (!device)
        device = "/dev/video16";
    /* Callers resolving via encoder_device() pass the real node; keep the
     * fallback for direct C callers, but scan by QUERYCAP if the default
     * node is occupied by a VFE video node after IFE980 FD is enabled. */
    char resolved[64];
    if (strcmp(device, "/dev/video16") == 0) {
        int probe = open(device, O_RDWR | O_NONBLOCK | O_CLOEXEC);
        struct v4l2_capability cap;
        int is_iris = 0;
        if (probe >= 0) {
            memset(&cap, 0, sizeof(cap));
            if (xioctl(probe, VIDIOC_QUERYCAP, &cap) == 0 &&
                strcmp((char *)cap.driver, "iris_driver") == 0 &&
                strstr((char *)cap.card, "Encoder"))
                is_iris = 1;
            close(probe);
        }
        if (!is_iris) {
            for (int i = 0; i < 96; i++) {
                snprintf(resolved, sizeof(resolved), "/dev/video%d", i);
                int fd = open(resolved, O_RDWR | O_NONBLOCK | O_CLOEXEC);
                if (fd < 0)
                    continue;
                memset(&cap, 0, sizeof(cap));
                int ok = xioctl(fd, VIDIOC_QUERYCAP, &cap) == 0 &&
                         strcmp((char *)cap.driver, "iris_driver") == 0 &&
                         strstr((char *)cap.card, "Encoder");
                close(fd);
                if (ok) {
                    device = resolved;
                    is_iris = 1;
                    break;
                }
            }
        }
    }
    if (width < 128 || height < 128 || (width & 1) || (height & 1) ||
        width > 3840 || height > 2160) {
        set_err(err, errlen, "invalid encoder size %dx%d", width, height);
        return NULL;
    }
    if (fps <= 0)
        fps = 30;
    if (bitrate <= 0)
        bitrate = 8000000;
    if (gop <= 0)
        gop = fps;

    struct dx_enc *e = calloc(1, sizeof(*e));
    if (!e) {
        set_err(err, errlen, "out of memory");
        return NULL;
    }
    e->fd = -1;
    e->width = width;
    e->height = height;
    e->fps = fps;
    e->codec = codec ? 1 : 0;
    e->fd = open(device, O_RDWR | O_NONBLOCK | O_CLOEXEC);
    if (e->fd < 0) {
        set_err(err, errlen, "open %s: %s", device, strerror(errno));
        free(e);
        return NULL;
    }

    uint32_t coded_fmt = e->codec ? V4L2_PIX_FMT_HEVC : V4L2_PIX_FMT_H264;
    struct v4l2_format fmt;
    memset(&fmt, 0, sizeof(fmt));
    fmt.type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
    fmt.fmt.pix_mp.width = (uint32_t)width;
    fmt.fmt.pix_mp.height = (uint32_t)height;
    fmt.fmt.pix_mp.pixelformat = coded_fmt;
    fmt.fmt.pix_mp.field = V4L2_FIELD_NONE;
    if (xioctl(e->fd, VIDIOC_S_FMT, &fmt) < 0) {
        set_err(err, errlen, "S_FMT coded: %s", strerror(errno));
        goto fail;
    }
    if (fmt.fmt.pix_mp.pixelformat != coded_fmt) {
        set_err(err, errlen, "encoder does not support coded format %#x", coded_fmt);
        goto fail;
    }
    int capture_interval = 0;
    struct v4l2_fmtdesc desc;
    memset(&desc, 0, sizeof(desc));
    desc.type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
    while (xioctl(e->fd, VIDIOC_ENUM_FMT, &desc) == 0) {
        if (desc.pixelformat == coded_fmt)
            capture_interval = !!(desc.flags & V4L2_FMT_FLAG_ENC_CAP_FRAME_INTERVAL);
        desc.index++;
    }

    memset(&fmt, 0, sizeof(fmt));
    fmt.type = V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE;
    fmt.fmt.pix_mp.width = (uint32_t)width;
    fmt.fmt.pix_mp.height = (uint32_t)height;
    fmt.fmt.pix_mp.pixelformat = V4L2_PIX_FMT_NV12;
    fmt.fmt.pix_mp.field = V4L2_FIELD_NONE;
    if (xioctl(e->fd, VIDIOC_S_FMT, &fmt) < 0) {
        set_err(err, errlen, "S_FMT raw: %s", strerror(errno));
        goto fail;
    }
    if (fmt.fmt.pix_mp.pixelformat != V4L2_PIX_FMT_NV12) {
        set_err(err, errlen, "encoder does not accept NV12 (got %#x)",
                fmt.fmt.pix_mp.pixelformat);
        goto fail;
    }
    if (fmt.fmt.pix_mp.num_planes != 1) {
        set_err(err, errlen, "unexpected NV12 plane count %u",
                fmt.fmt.pix_mp.num_planes);
        goto fail;
    }
    /* Iris pads input to its macroblock/stride alignment (for example
     * 816x612 becomes 896x640 with bytesperline 896). Keep the requested
     * visible size as the crop region and pad the NV12 input here. */
    if (fmt.fmt.pix_mp.width < (uint32_t)width ||
        fmt.fmt.pix_mp.height < (uint32_t)height ||
        fmt.fmt.pix_mp.width > 3840 || fmt.fmt.pix_mp.height > 2160) {
        set_err(err, errlen, "unexpected encoder input size %ux%u",
                fmt.fmt.pix_mp.width, fmt.fmt.pix_mp.height);
        goto fail;
    }
    e->enc_width = fmt.fmt.pix_mp.width;
    e->enc_height = fmt.fmt.pix_mp.height;
    e->stride = fmt.fmt.pix_mp.plane_fmt[0].bytesperline;
    if (e->stride < e->enc_width)
        e->stride = e->enc_width;
    e->out_size = fmt.fmt.pix_mp.plane_fmt[0].sizeimage;
    if (e->out_size < e->stride * e->enc_height * 3 / 2)
        e->out_size = e->stride * e->enc_height * 3 / 2;

    struct v4l2_selection crop;
    memset(&crop, 0, sizeof(crop));
    crop.type = V4L2_BUF_TYPE_VIDEO_OUTPUT;
    crop.target = V4L2_SEL_TGT_CROP;
    crop.r.width = (uint32_t)width;
    crop.r.height = (uint32_t)height;
    if (xioctl(e->fd, VIDIOC_S_SELECTION, &crop) < 0) {
        set_err(err, errlen, "S_SELECTION crop: %s", strerror(errno));
        goto fail;
    }

    if (e->codec) {
#ifdef V4L2_CID_MPEG_VIDEO_HEVC_PROFILE
        if (set_control(e->fd, V4L2_CID_MPEG_VIDEO_HEVC_PROFILE,
                        V4L2_MPEG_VIDEO_HEVC_PROFILE_MAIN, 1, err, errlen) < 0)
            goto fail;
#endif
    } else {
#ifdef V4L2_CID_MPEG_VIDEO_H264_PROFILE
        if (set_control(e->fd, V4L2_CID_MPEG_VIDEO_H264_PROFILE,
                        V4L2_MPEG_VIDEO_H264_PROFILE_HIGH, 1, err, errlen) < 0)
            goto fail;
#endif
    }
    if (set_control(e->fd, V4L2_CID_MPEG_VIDEO_B_FRAMES, 0, 1, err, errlen) < 0)
        goto fail;
    if (set_control(e->fd, V4L2_CID_MPEG_VIDEO_GOP_SIZE, gop, 1, err, errlen) < 0)
        goto fail;
    /* Optional controls vary across kernels; only report hard failures on
     * the rate-control pair below. */
    set_control(e->fd, V4L2_CID_MPEG_VIDEO_HEADER_MODE,
                V4L2_MPEG_VIDEO_HEADER_MODE_JOINED_WITH_1ST_FRAME, 0, err, errlen);
    set_control(e->fd, V4L2_CID_MPEG_VIDEO_PREPEND_SPSPPS_TO_IDR, 1, 0, err, errlen);
    if (set_control(e->fd, V4L2_CID_MPEG_VIDEO_FRAME_RC_ENABLE, 1, 1, err, errlen) < 0)
        goto fail;
    if (set_control(e->fd, V4L2_CID_MPEG_VIDEO_BITRATE_MODE,
                    V4L2_MPEG_VIDEO_BITRATE_MODE_VBR, 1, err, errlen) < 0)
        goto fail;
    if (set_control(e->fd, V4L2_CID_MPEG_VIDEO_BITRATE, bitrate, 1, err, errlen) < 0)
        goto fail;
    {
        int peak = bitrate + bitrate / 4;
        if (peak > 245000000)
            peak = 245000000;
        if (set_control(e->fd, V4L2_CID_MPEG_VIDEO_BITRATE_PEAK, peak, 1,
                        err, errlen) < 0)
            goto fail;
    }
    if (set_frame_interval(e->fd, V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE, fps,
                           err, errlen) < 0)
        goto fail;
    if (capture_interval) {
        if (set_frame_interval(e->fd, V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE, fps,
                               err, errlen) < 0)
            goto fail;
    }

    /* Rate-control setup can resize coded buffers; refresh CAPTURE before
     * allocating either queue. */
    memset(&fmt, 0, sizeof(fmt));
    fmt.type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
    fmt.fmt.pix_mp.width = (uint32_t)width;
    fmt.fmt.pix_mp.height = (uint32_t)height;
    fmt.fmt.pix_mp.pixelformat = coded_fmt;
    fmt.fmt.pix_mp.field = V4L2_FIELD_NONE;
    if (xioctl(e->fd, VIDIOC_S_FMT, &fmt) < 0) {
        set_err(err, errlen, "refresh S_FMT coded: %s", strerror(errno));
        goto fail;
    }

    unsigned int types[2] = {V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE,
                             V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE};
    for (int ti = 0; ti < 2; ti++) {
        unsigned int type = types[ti];
        struct v4l2_requestbuffers req;
        memset(&req, 0, sizeof(req));
        req.type = type;
        req.memory = V4L2_MEMORY_MMAP;
        req.count = NUM_BUFS;
        if (xioctl(e->fd, VIDIOC_REQBUFS, &req) < 0) {
            set_err(err, errlen, "REQBUFS type=%u: %s", type, strerror(errno));
            goto fail;
        }
        if (req.count == 0 || req.count > MAX_BUFS) {
            set_err(err, errlen, "REQBUFS type=%u returned %u", type, req.count);
            goto fail;
        }
        if (ti == 0)
            e->n_out = req.count;
        else
            e->n_cap = req.count;
        for (unsigned int i = 0; i < req.count; i++) {
            struct v4l2_plane planes[1];
            struct v4l2_buffer buf;
            memset(planes, 0, sizeof(planes));
            memset(&buf, 0, sizeof(buf));
            buf.type = type;
            buf.memory = V4L2_MEMORY_MMAP;
            buf.index = i;
            buf.length = 1;
            buf.m.planes = planes;
            if (xioctl(e->fd, VIDIOC_QUERYBUF, &buf) < 0) {
                set_err(err, errlen, "QUERYBUF type=%u index=%u: %s",
                        type, i, strerror(errno));
                goto fail;
            }
            size_t length = planes[0].length;
            void *addr = mmap(NULL, length, PROT_READ | PROT_WRITE, MAP_SHARED,
                              e->fd, (off_t)planes[0].m.mem_offset);
            if (addr == MAP_FAILED) {
                set_err(err, errlen, "mmap type=%u index=%u: %s",
                        type, i, strerror(errno));
                goto fail;
            }
            if (ti == 0) {
                e->out[i].addr = addr;
                e->out[i].length = length;
                e->out_busy[i] = 0;
            } else {
                e->cap[i].addr = addr;
                e->cap[i].length = length;
                if (queue_capture(e, i, err, errlen) < 0)
                    goto fail;
            }
        }
    }

    unsigned int type = V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE;
    if (xioctl(e->fd, VIDIOC_STREAMON, &type) < 0) {
        set_err(err, errlen, "STREAMON output: %s", strerror(errno));
        goto fail;
    }
    e->out_on = 1;
    type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
    if (xioctl(e->fd, VIDIOC_STREAMON, &type) < 0) {
        set_err(err, errlen, "STREAMON capture: %s", strerror(errno));
        goto fail;
    }
    e->cap_on = 1;
    return e;

fail:
    dx_enc_close(e);
    return NULL;
}

int dx_enc_push(struct dx_enc *e, const uint8_t *nv12, size_t len,
                dx_packet_cb cb, void *ctx, char *err, size_t errlen) {
    if (!e || !nv12 || !len) {
        set_err(err, errlen, "invalid push arguments");
        return -1;
    }
    const size_t visible_len = (size_t)e->width * e->height * 3 / 2;
    if (len < visible_len) {
        set_err(err, errlen, "NV12 frame %zu shorter than visible %zu",
                len, visible_len);
        return -1;
    }
    int idx = -1;
    for (unsigned int i = 0; i < e->n_out; i++) {
        if (!e->out_busy[i]) {
            idx = (int)i;
            break;
        }
    }
    if (idx < 0) {
        reclaim_output(e);
        int produced = 0;
        if (drain_capture(e, cb, ctx, &produced, err, errlen) < 0)
            return -1;
        reclaim_output(e);
        for (unsigned int i = 0; i < e->n_out; i++) {
            if (!e->out_busy[i]) {
                idx = (int)i;
                break;
            }
        }
        if (idx < 0) {
            set_err(err, errlen, "no free encoder output buffer");
            return -1;
        }
    }
    uint8_t *dst = (uint8_t *)e->out[idx].addr;
    const size_t dst_stride = e->stride;
    const size_t dst_height = e->enc_height;
    const size_t visible_height = (size_t)e->height;
    const size_t visible_width = (size_t)e->width;
    if (dst_stride == visible_width && dst_height == visible_height) {
        memcpy(dst, nv12, visible_len);
    } else {
        uint8_t *dst_y = dst;
        uint8_t *dst_uv = dst + dst_stride * dst_height;
        memset(dst_y, 16, dst_stride * dst_height);
        memset(dst_uv, 128, dst_stride * (dst_height / 2));
        for (size_t row = 0; row < visible_height; row++)
            memcpy(dst_y + row * dst_stride, nv12 + row * visible_width,
                   visible_width);
        const uint8_t *src_uv = nv12 + visible_width * visible_height;
        for (size_t row = 0; row < visible_height / 2; row++)
            memcpy(dst_uv + row * dst_stride, src_uv + row * visible_width,
                   visible_width);
    }

    struct v4l2_plane planes[1];
    struct v4l2_buffer buf;
    memset(planes, 0, sizeof(planes));
    memset(&buf, 0, sizeof(buf));
    buf.type = V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE;
    buf.memory = V4L2_MEMORY_MMAP;
    buf.index = (uint32_t)idx;
    buf.length = 1;
    buf.m.planes = planes;
    planes[0].bytesused = (uint32_t)e->out_size;
    planes[0].length = (uint32_t)e->out[idx].length;
    if (xioctl(e->fd, VIDIOC_QBUF, &buf) < 0) {
        set_err(err, errlen, "QBUF output %d: %s", idx, strerror(errno));
        return -1;
    }
    e->out_busy[idx] = 1;

    /* Stateful I-P encoding without B-frames is one input -> one output.
     * Wait for this frame's coded packet so the caller can stream it to disk
     * and the bounded queue never accumulates uncompressed frames. */
    int produced = 0;
    for (int tries = 0; tries < 200 && produced == 0; tries++) {
        struct pollfd pfd;
        pfd.fd = e->fd;
        pfd.events = POLLIN;
        pfd.revents = 0;
        int ret = poll(&pfd, 1, 100);
        if (ret < 0) {
            if (errno == EINTR)
                continue;
            set_err(err, errlen, "poll encoder: %s", strerror(errno));
            return -1;
        }
        if (ret > 0 && (pfd.revents & (POLLERR | POLLHUP | POLLNVAL))) {
            set_err(err, errlen, "encoder poll error revents=%#x", pfd.revents);
            return -1;
        }
        if (drain_capture(e, cb, ctx, &produced, err, errlen) < 0)
            return -1;
        reclaim_output(e);
    }
    if (produced == 0) {
        set_err(err, errlen, "encoder produced no packet within timeout");
        return -1;
    }
    return 0;
}

int dx_enc_finish(struct dx_enc *e, dx_packet_cb cb, void *ctx,
                  char *err, size_t errlen) {
    if (!e)
        return 0;
    int produced = 0;
    for (int tries = 0; tries < 20; tries++) {
        reclaim_output(e);
        if (drain_capture(e, cb, ctx, &produced, err, errlen) < 0)
            return -1;
        int busy = 0;
        for (unsigned int i = 0; i < e->n_out; i++)
            busy |= e->out_busy[i];
        if (!busy && produced == 0)
            break;
        struct pollfd pfd = {.fd = e->fd, .events = POLLIN, .revents = 0};
        poll(&pfd, 1, 20);
        produced = 0;
    }
    return 0;
}

void dx_enc_close(struct dx_enc *e) {
    if (!e)
        return;
    if (e->fd >= 0) {
        if (e->cap_on) {
            unsigned int type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
            xioctl(e->fd, VIDIOC_STREAMOFF, &type);
        }
        if (e->out_on) {
            unsigned int type = V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE;
            xioctl(e->fd, VIDIOC_STREAMOFF, &type);
        }
    }
    for (unsigned int i = 0; i < e->n_out; i++)
        if (e->out[i].addr)
            munmap(e->out[i].addr, e->out[i].length);
    for (unsigned int i = 0; i < e->n_cap; i++)
        if (e->cap[i].addr)
            munmap(e->cap[i].addr, e->cap[i].length);
    if (e->fd >= 0)
        close(e->fd);
    free(e);
}
