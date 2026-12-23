/* Direct invocation test for stock ArcSoft HDR detector (format 0x802):
 * two-plane Y + UV (NV21/NV12 style), dlsym'd from the cleared/shimmed .so. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

typedef struct {
    uint32_t format;
    uint32_t width;
    uint32_t height;
    uint32_t reserved0;
    uint8_t *plane1;
    uint8_t *plane2;
    uint64_t reserved1;
    uint64_t reserved2;
    uint32_t stride;
    uint32_t stride2;
    uint32_t rest[16];
} HDRDParam;

typedef int (*init_fn)(void **handle, int flag);
typedef int (*process_fn)(void *handle, HDRDParam *param, int mode, uint32_t out[2], int *decision);
typedef int (*uninit_fn)(void **handle);

int main(int argc, char **argv) {
    const char *lib = argc > 1 ? argv[1] : "/tmp/dux-stock-probe/libs/libarcsoft_hdr_detection.so";
    void *so = dlopen(lib, RTLD_NOW | RTLD_GLOBAL);
    if (!so) { fprintf(stderr, "dlopen: %s\n", dlerror()); return 3; }
    init_fn init = (init_fn)dlsym(so, "ARC_HDRD_Init");
    process_fn process = (process_fn)dlsym(so, "ARC_HDRD_Process");
    uninit_fn uninit = (uninit_fn)dlsym(so, "ARC_HDRD_Uninit");
    if (!init || !process || !uninit) { fprintf(stderr, "missing symbols\n"); return 4; }
    setvbuf(stdout, NULL, _IONBF, 0);
    void *handle = NULL;
    int r = init(&handle, 0);
    printf("init=%d handle=%p\n", r, handle);
    if (r != 0) { _exit(1); }

    const uint32_t w = 640, h = 480;
    uint8_t *y = malloc(w * h);
    uint8_t *uv = malloc(w * h / 2);
    if (!y || !uv) return 5;
    for (uint32_t yy = 0; yy < h; yy++)
        for (uint32_t xx = 0; xx < w; xx++) {
            /* bright sky upper 60%, dark ground lower 40% */
            y[yy * w + xx] = yy < h * 6 / 10 ? (uint8_t)(220 - (xx * 30 / w)) : (uint8_t)(45 + (xx * 20 / w));
        }
    memset(uv, 128, w * h / 2);

    HDRDParam p;
    memset(&p, 0, sizeof(p));
    p.format = 0x802;
    p.width = w;
    p.height = h;
    p.plane1 = y;
    p.plane2 = uv;
    p.stride = w;
    p.stride2 = w;

    for (int mode = 0; mode <= 1; mode++) {
        uint32_t out[2] = {0, 0};
        int decision = -1;
        memset(&p.rest, 0, sizeof(p.rest));
        r = process(handle, &p, mode, out, &decision);
        printf("process mode=%d ret=%d out=[%08x %08x] f=[%g %g] decision=%d\n",
               mode, r, out[0], out[1],
               *(float *)&out[0], *(float *)&out[1], decision);
    }
    int u = uninit(&handle);
    printf("uninit=%d\n", u);
    fflush(NULL);
    _exit(0);
}
