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

/* libandroid asset manager backed by DUXCAMERA_STOCK_ASSETS. Stock Meishe
 * reads its license/model/LUT via AAssetManager_open; BST helpers use the
 * same assets tree but do not touch this API. */
#include <dirent.h>
#include <limits.h>
#include <sys/stat.h>

typedef struct AAsset {
    FILE *fp;
    long length;
} AAsset;
typedef struct AAssetDir {
    DIR *dir;
    char root[PATH_MAX];
    char path[PATH_MAX];
    struct dirent *entry;
} AAssetDir;
typedef struct AAssetManager {
    char root[PATH_MAX];
    int initialized;
} AAssetManager;

static void asset_root_init(AAssetManager *m) {
    if (!m || m->initialized) return;
    const char *root = getenv("DUXCAMERA_STOCK_ASSETS");
    if (!root || !*root) root = ".";
    snprintf(m->root, sizeof(m->root), "%s", root);
    m->initialized = 1;
}

static AAssetManager g_asset_manager;

AAssetManager *AAssetManager_fromJava(void *env, void *javaAssetManager) {
    (void)env; (void)javaAssetManager;
    asset_root_init(&g_asset_manager);
    return &g_asset_manager;
}
AAssetManager *AAssetManager_fromJava_dup(void *env, void *m) { return AAssetManager_fromJava(env, m); }
AAssetDir *AAssetManager_openDir(AAssetManager *m, const char *name) {
    if (!m) return NULL;
    asset_root_init(m);
    AAssetDir *d = calloc(1, sizeof(*d));
    if (!d) return NULL;
    snprintf(d->root, sizeof(d->root), "%s", m->root);
    snprintf(d->path, sizeof(d->path), "%s/%s", m->root, name && *name ? name : "");
    d->dir = opendir(d->path);
    if (!d->dir) { free(d); return NULL; }
    return d;
}
const char *AAssetDir_getNextFileName(AAssetDir *d) {
    if (!d || !d->dir) return NULL;
    d->entry = readdir(d->dir);
    while (d->entry && (!strcmp(d->entry->d_name, ".") || !strcmp(d->entry->d_name, "..")))
        d->entry = readdir(d->dir);
    return d->entry ? d->entry->d_name : NULL;
}
void AAssetDir_close(AAssetDir *d) {
    if (!d) return;
    if (d->dir) closedir(d->dir);
    free(d);
}
AAsset *AAssetManager_open(AAssetManager *m, const char *name, int mode) {
    (void)mode;
    if (!m || !name) return NULL;
    asset_root_init(m);
    char path[PATH_MAX];
    const char *rel = name;
    if (!strncmp(rel, "assets:/", 8)) rel += 8;
    while (*rel == '/') rel++;
    snprintf(path, sizeof(path), "%s/%s", m->root, rel);
    FILE *fp = fopen(path, "rb");
    if (!fp) return NULL;
    fseek(fp, 0, SEEK_END);
    long len = ftell(fp);
    fseek(fp, 0, SEEK_SET);
    AAsset *a = calloc(1, sizeof(*a));
    if (!a) { fclose(fp); return NULL; }
    a->fp = fp;
    a->length = len < 0 ? 0 : len;
    return a;
}
int AAsset_read(AAsset *a, void *buf, size_t count) {
    if (!a || !a->fp) return -1;
    return (int)fread(buf, 1, count, a->fp);
}
void AAsset_close(AAsset *a) {
    if (!a) return;
    if (a->fp) fclose(a->fp);
    free(a);
}
off_t AAsset_seek(AAsset *a, off_t offset, int whence) {
    if (!a || !a->fp) return -1;
    if (fseeko(a->fp, offset, whence) != 0) return -1;
    return ftello(a->fp);
}
long long AAsset_seek64(AAsset *a, long long offset, int whence) {
    return (long long)AAsset_seek(a, (off_t)offset, whence);
}
int64_t AAsset_getLength64(AAsset *a) { return a ? (int64_t)a->length : 0; }
int AAsset_getLength(AAsset *a) { return a ? (int)a->length : 0; }
int64_t AAsset_getRemainingLength64(AAsset *a) {
    if (!a || !a->fp) return 0;
    long pos = ftell(a->fp);
    return pos < 0 ? 0 : (int64_t)(a->length - pos);
}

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
/* Bionic and glibc use different langinfo item numbers. libc++'s locale
 * calls nl_langinfo(51); glibc returns an invalid "pointer" for that bionic
 * item, so validate the result and fall back to a safe empty string. */
/* Android bionic's pthread_attr_t is 56 bytes while glibc aarch64's is 64
 * bytes. Stock NDK libc++ allocates bionic-sized attr objects (often on the
 * stack next to a canary); letting glibc write 64 bytes corrupts them.
 * Keep bionic attr state in a side table and translate at pthread_create. */
#include <pthread.h>
typedef struct { void *key; size_t stack_size; int detach; int used; } DuxAttr;
static DuxAttr dux_attrs[64];
static pthread_mutex_t dux_attrs_lock = PTHREAD_MUTEX_INITIALIZER;

static DuxAttr *dux_attr_find(void *key, int create) {
    for (int i = 0; i < 64; i++) if (dux_attrs[i].used && dux_attrs[i].key == key) return &dux_attrs[i];
    if (!create) return NULL;
    for (int i = 0; i < 64; i++) if (!dux_attrs[i].used) {
        dux_attrs[i].used = 1; dux_attrs[i].key = key; dux_attrs[i].stack_size = 0; dux_attrs[i].detach = 0;
        return &dux_attrs[i];
    }
    return NULL;
}
int pthread_attr_init(pthread_attr_t *attr) {
    memset(attr, 0, 56);
    pthread_mutex_lock(&dux_attrs_lock);
    dux_attr_find(attr, 1);
    pthread_mutex_unlock(&dux_attrs_lock);
    return 0;
}
int pthread_attr_destroy(pthread_attr_t *attr) {
    pthread_mutex_lock(&dux_attrs_lock);
    DuxAttr *r = dux_attr_find(attr, 0);
    if (r) r->used = 0;
    pthread_mutex_unlock(&dux_attrs_lock);
    return 0;
}
int pthread_attr_setdetachstate(pthread_attr_t *attr, int state) {
    pthread_mutex_lock(&dux_attrs_lock);
    DuxAttr *r = dux_attr_find(attr, 1);
    if (r) r->detach = state;
    pthread_mutex_unlock(&dux_attrs_lock);
    return 0;
}
int pthread_attr_setstacksize(pthread_attr_t *attr, size_t size) {
    pthread_mutex_lock(&dux_attrs_lock);
    DuxAttr *r = dux_attr_find(attr, 1);
    if (r) r->stack_size = size;
    pthread_mutex_unlock(&dux_attrs_lock);
    return 0;
}
int pthread_create(pthread_t *thread, const pthread_attr_t *attr, void *(*start)(void*), void *arg) {
    static int (*real_create)(pthread_t*, const pthread_attr_t*, void *(*)(void*), void*) = NULL;
    if (!real_create) real_create = dlsym(RTLD_NEXT, "pthread_create");
    DuxAttr saved = {0};
    int found = 0;
    if (attr) {
        pthread_mutex_lock(&dux_attrs_lock);
        DuxAttr *r = dux_attr_find((void*)attr, 0);
        if (r) { saved = *r; found = 1; }
        pthread_mutex_unlock(&dux_attrs_lock);
    }
    if (!found) return real_create(thread, attr, start, arg);
    static int (*real_init)(pthread_attr_t*) = NULL;
    static int (*real_setdetach)(pthread_attr_t*, int) = NULL;
    static int (*real_setstack)(pthread_attr_t*, size_t) = NULL;
    static int (*real_destroy)(pthread_attr_t*) = NULL;
    if (!real_init) real_init = dlsym(RTLD_NEXT, "pthread_attr_init");
    if (!real_setdetach) real_setdetach = dlsym(RTLD_NEXT, "pthread_attr_setdetachstate");
    if (!real_setstack) real_setstack = dlsym(RTLD_NEXT, "pthread_attr_setstacksize");
    if (!real_destroy) real_destroy = dlsym(RTLD_NEXT, "pthread_attr_destroy");
    pthread_attr_t ga;
    real_init(&ga);
    if (saved.detach) real_setdetach(&ga, saved.detach);
    if (saved.stack_size) real_setstack(&ga, saved.stack_size);
    int ret = real_create(thread, &ga, start, arg);
    real_destroy(&ga);
    return ret;
}

char *nl_langinfo(int item) {
    static char empty[] = "";
    static char codeset[] = "UTF-8";
    if (item == 14) return codeset; /* CODESET in both bionic and glibc */
    static char *(*real)(int);
    if (!real) real = dlsym(RTLD_NEXT, "nl_langinfo");
    if (!real) return empty;
    char *p = real(item);
    if ((uintptr_t)p < 0x10000u) return empty;
    return p;
}
char *nl_langinfo_l(int item, void *locale) {
    static char empty[] = "";
    static char *(*real)(int, void *);
    if (!real) real = dlsym(RTLD_NEXT, "nl_langinfo_l");
    if (!real) return empty;
    char *p = real(item, locale);
    if ((uintptr_t)p < 0x10000u) return empty;
    return p;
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
int fseek(FILE *stream, long offset, int whence) {
    static int (*real)(FILE *, long, int);
    if (!real) real = dlsym(RTLD_NEXT, "fseek");
    return real(map_stream(stream), offset, whence);
}
int fseeko(FILE *stream, off_t offset, int whence) {
    static int (*real)(FILE *, off_t, int);
    if (!real) real = dlsym(RTLD_NEXT, "fseeko");
    return real(map_stream(stream), offset, whence);
}
long ftell(FILE *stream) {
    static long (*real)(FILE *);
    if (!real) real = dlsym(RTLD_NEXT, "ftell");
    return real(map_stream(stream));
}
off_t ftello(FILE *stream) {
    static off_t (*real)(FILE *);
    if (!real) real = dlsym(RTLD_NEXT, "ftello");
    return real(map_stream(stream));
}
void rewind(FILE *stream) {
    static void (*real)(FILE *);
    if (!real) real = dlsym(RTLD_NEXT, "rewind");
    real(map_stream(stream));
}
int ferror(FILE *stream) {
    static int (*real)(FILE *);
    if (!real) real = dlsym(RTLD_NEXT, "ferror");
    return real(map_stream(stream));
}
void clearerr(FILE *stream) {
    static void (*real)(FILE *);
    if (!real) real = dlsym(RTLD_NEXT, "clearerr");
    real(map_stream(stream));
}
int getc(FILE *stream) {
    static int (*real)(FILE *);
    if (!real) real = dlsym(RTLD_NEXT, "getc");
    return real(map_stream(stream));
}
int ungetc(int c, FILE *stream) {
    static int (*real)(int, FILE *);
    if (!real) real = dlsym(RTLD_NEXT, "ungetc");
    return real(c, map_stream(stream));
}
int setvbuf(FILE *stream, char *buf, int mode, size_t size) {
    static int (*real)(FILE *, char *, int, size_t);
    if (!real) real = dlsym(RTLD_NEXT, "setvbuf");
    return real(map_stream(stream), buf, mode, size);
}
int feof(FILE *stream) {
    static int (*real)(FILE *);
    if (!real)
        real = dlsym(RTLD_NEXT, "feof");
    return real(map_stream(stream));
}
void __pthread_cleanup_push(void *a, void *b, void *c) { (void)a; (void)b; (void)c; }
void __pthread_cleanup_pop(void *a, int b) { (void)a; (void)b; }
