/* Minimal Android/glibc compatibility symbols for direct stock library tests. */
#include <dlfcn.h>
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/types.h>
#include <unistd.h>

/* Bionic's stdin/stdout/stderr storage symbol. Logging code may reference it
 * even when it never actually writes through it; provide a large zeroed
 * placeholder so symbol resolution succeeds. */
char __sF[4096];
uintptr_t __stack_chk_guard = 0x595152534b5f4755ULL;
const unsigned short _ctype_[257];

size_t __strlen_chk(const char *s, size_t max) { (void)max; return strlen(s); }
char *__strchr_chk(const char *s, int c, size_t max) { (void)max; return (char *)strchr(s, c); }
char *__strcat_chk(char *dst, const char *src, size_t max) { (void)max; return strcat(dst, src); }
void *__memcpy_chk(void *dst, const void *src, size_t n, size_t max) { (void)max; return memcpy(dst, src, n); }
void *__memmove_chk(void *dst, const void *src, size_t n, size_t max) { (void)max; return memmove(dst, src, n); }
void *__memset_chk(void *dst, int c, size_t n, size_t max) { (void)max; return memset(dst, c, n); }
int __vsnprintf_chk(char *str, size_t n, int flag, size_t max, const char *fmt, va_list ap) {
    (void)flag; (void)max; return vsnprintf(str, n, fmt, ap);
}
int __vsprintf_chk(char *str, int flag, size_t max, const char *fmt, va_list ap) {
    (void)flag; (void)max; return vsprintf(str, fmt, ap);
}
ssize_t __read_chk(int fd, void *buf, size_t count, size_t max) {
    (void)max; return read(fd, buf, count);
}
ssize_t __write_chk(int fd, const void *buf, size_t count, size_t max) {
    (void)max; return write(fd, buf, count);
}
int __open_2(const char *path, int flags) { return open(path, flags); }
int *__errno(void) { return &errno; }
int __gnu_strerror_r(int errnum, char *buf, size_t buflen) {
    if (!buf || !buflen) return -1;
    snprintf(buf, buflen, "%s", strerror(errnum));
    return 0;
}

/* libandroid / libjnigraphics stubs: enough to resolve and load code that
 * only touches these when an Android asset/bitmap API is actually used. */
typedef struct AAsset AAsset;
typedef struct AAssetDir AAssetDir;
typedef struct AAssetManager AAssetManager;
AAssetManager *AAssetManager_fromJava(void *env, void *javaAssetManager) { (void)env; (void)javaAssetManager; return NULL; }
AAssetManager *AAssetManager_fromJava_dup(void *env, void *m) { return AAssetManager_fromJava(env, m); }
AAssetDir *AAssetManager_openDir(AAssetManager *m, const char *name) { (void)m; (void)name; return NULL; }
AAsset *AAssetManager_open(AAssetManager *m, const char *name, int mode) { (void)m; (void)name; (void)mode; return NULL; }
const char *AAssetDir_getNextFileName(AAssetDir *d) { (void)d; return NULL; }
void AAssetDir_close(AAssetDir *d) { (void)d; }
int AAsset_read(AAsset *a, void *buf, size_t count) { (void)a; (void)buf; (void)count; return -1; }
void AAsset_close(AAsset *a) { (void)a; }
off_t AAsset_seek(AAsset *a, off_t offset, int whence) { (void)a; (void)offset; (void)whence; return -1; }
long long AAsset_seek64(AAsset *a, long long offset, int whence) { (void)a; (void)offset; (void)whence; return -1; }
int64_t AAsset_getLength64(AAsset *a) { (void)a; return 0; }
int AAsset_getLength(AAsset *a) { (void)a; return 0; }
int64_t AAsset_getRemainingLength64(AAsset *a) { (void)a; return 0; }

int AndroidBitmap_getInfo(void *env, void *jbitmap, void *info) { (void)env; (void)jbitmap; (void)info; return -1; }
int AndroidBitmap_lockPixels(void *env, void *jbitmap, void **addr) { (void)env; (void)jbitmap; if (addr) *addr = NULL; return -1; }
int AndroidBitmap_unlockPixels(void *env, void *jbitmap) { (void)env; (void)jbitmap; return -1; }

int __android_log_print(int prio, const char *tag, const char *fmt, ...) {
    (void)prio;
    (void)tag;
    va_list ap;
    va_start(ap, fmt);
    int ret = vfprintf(stderr, fmt, ap);
    va_end(ap);
    return ret;
}

int __android_log_vprint(int prio, const char *tag, const char *fmt, va_list ap) {
    (void)prio;
    (void)tag;
    return vfprintf(stderr, fmt, ap);
}

int __android_log_write(int prio, const char *tag, const char *text) {
    (void)prio;
    (void)tag;
    return fputs(text, stderr);
}

void __android_log_assert(const char *cond, const char *tag, const char *fmt, ...) {
    (void)cond;
    (void)tag;
    va_list ap;
    va_start(ap, fmt);
    vfprintf(stderr, fmt, ap);
    va_end(ap);
    fputc('\n', stderr);
    __builtin_trap();
}

void android_set_abort_message(const char *msg) {
    if (msg)
        fprintf(stderr, "android abort: %s\n", msg);
}

int __system_property_get(const char *name, char *value) {
    (void)name;
    if (value)
        value[0] = '\0';
    return 0;
}

/* Bionic code resolves stderr/stdout to the `__sF` array above, while glibc
 * stdio expects its own FILE structs. Interpose stream-taking stdio entry
 * points and redirect libc FILE pointers in the __sF region to glibc stderr. */
static FILE *map_stream(FILE *stream) {
    uintptr_t p = (uintptr_t)stream;
    uintptr_t base = (uintptr_t)__sF;
    if (p >= base && p < base + sizeof(__sF))
        return stderr;
    return stream;
}

#define REAL_STDIO(ret, name, args, call)                                  \
    ret name args {                                                        \
        static ret (*real)(args);                                          \
        if (!real)                                                         \
            real = dlsym(RTLD_NEXT, #name);                                 \
        return real call;                                                  \
    }

int fprintf(FILE *stream, const char *fmt, ...) {
    static int (*real)(FILE *, const char *, ...);
    if (!real)
        real = dlsym(RTLD_NEXT, "fprintf");
    va_list ap;
    va_start(ap, fmt);
    int r = real(map_stream(stream), fmt, ap);
    va_end(ap);
    return r;
}

int vfprintf(FILE *stream, const char *fmt, va_list ap) {
    static int (*real)(FILE *, const char *, va_list);
    if (!real)
        real = dlsym(RTLD_NEXT, "vfprintf");
    return real(map_stream(stream), fmt, ap);
}

int fputs(const char *s, FILE *stream) {
    static int (*real)(const char *, FILE *);
    if (!real)
        real = dlsym(RTLD_NEXT, "fputs");
    return real(s, map_stream(stream));
}

int fputc(int c, FILE *stream) {
    static int (*real)(int, FILE *);
    if (!real)
        real = dlsym(RTLD_NEXT, "fputc");
    return real(c, map_stream(stream));
}

int putc(int c, FILE *stream) { return fputc(c, stream); }
int fgetc(FILE *stream) {
    static int (*real)(FILE *);
    if (!real)
        real = dlsym(RTLD_NEXT, "fgetc");
    return real(map_stream(stream));
}
char *fgets(char *buf, int n, FILE *stream) {
    static char *(*real)(char *, int, FILE *);
    if (!real)
        real = dlsym(RTLD_NEXT, "fgets");
    return real(buf, n, map_stream(stream));
}
size_t fwrite(const void *ptr, size_t size, size_t n, FILE *stream) {
    static size_t (*real)(const void *, size_t, size_t, FILE *);
    if (!real)
        real = dlsym(RTLD_NEXT, "fwrite");
    return real(ptr, size, n, map_stream(stream));
}
size_t fread(void *ptr, size_t size, size_t n, FILE *stream) {
    static size_t (*real)(void *, size_t, size_t, FILE *);
    if (!real)
        real = dlsym(RTLD_NEXT, "fread");
    return real(ptr, size, n, map_stream(stream));
}
int fflush(FILE *stream) {
    static int (*real)(FILE *);
    if (!real)
        real = dlsym(RTLD_NEXT, "fflush");
    return real(stream ? map_stream(stream) : NULL);
}
int fileno(FILE *stream) {
    static int (*real)(FILE *);
    if (!real)
        real = dlsym(RTLD_NEXT, "fileno");
    return real(map_stream(stream));
}
int fclose(FILE *stream) {
    static int (*real)(FILE *);
    if (!real)
        real = dlsym(RTLD_NEXT, "fclose");
    return real(map_stream(stream));
}
int feof(FILE *stream) {
    static int (*real)(FILE *);
    if (!real)
        real = dlsym(RTLD_NEXT, "feof");
    return real(map_stream(stream));
}
void __pthread_cleanup_push(void *a, void *b, void *c) { (void)a; (void)b; (void)c; }
void __pthread_cleanup_pop(void *a, int b) { (void)a; (void)b; }
