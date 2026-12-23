#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <string.h>
#include <sys/ioctl.h>
#include <time.h>
#include <unistd.h>
#include <linux/videodev2.h>

/* Opens a v4l2loopback capture-facing device as the writer and fixes its
 * format to YUYV. Returns the fd or -errno. */
int dx_v4l2_writer_open(const char *path, int width, int height) {
    int fd = open(path, O_RDWR | O_CLOEXEC);
    if (fd < 0)
        return -errno;
    struct v4l2_format fmt;
    memset(&fmt, 0, sizeof(fmt));
    fmt.type = V4L2_BUF_TYPE_VIDEO_OUTPUT;
    fmt.fmt.pix.width = (uint32_t)width;
    fmt.fmt.pix.height = (uint32_t)height;
    fmt.fmt.pix.pixelformat = V4L2_PIX_FMT_YUYV;
    fmt.fmt.pix.field = V4L2_FIELD_NONE;
    fmt.fmt.pix.bytesperline = (uint32_t)(width * 2);
    fmt.fmt.pix.sizeimage = (uint32_t)(width * height * 2);
    if (ioctl(fd, VIDIOC_S_FMT, &fmt) != 0) {
        int err = errno;
        close(fd);
        return -err;
    }
    return fd;
}

/* Writes one packed YUYV frame. v4l2loopback's first write acquires the
 * output stream token and starts fileio buffers. Returns 0 on success. */
int dx_v4l2_writer_write(int fd, const void *data, int length) {
    const uint8_t *p = (const uint8_t *)data;
    int left = length;
    while (left > 0) {
        ssize_t n = write(fd, p, (size_t)left);
        if (n > 0) {
            p += n;
            left -= (int)n;
            continue;
        }
        if (n < 0 && errno == EINTR)
            continue;
        if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) {
            struct pollfd pollfd = { .fd = fd, .events = POLLOUT, .revents = 0 };
            int rc = poll(&pollfd, 1, 100);
            if (rc > 0)
                continue;
            if (rc == 0)
                return -ETIMEDOUT;
            if (errno == EINTR)
                continue;
            return -errno;
        }
        return n < 0 ? -errno : -EIO;
    }
    return 0;
}
