/* Stock Meishe beauty helper.
 *
 * Loads the private libNvEffectSdkCore.so copy from the user's stock
 * directory under a minimal fake JNIEnv that emulates only the Android
 * Context/PackageManager/SharedPreferences/ByteBuffer methods the SDK uses
 * while verifying its license and running the built-in "Beauty" effect.
 *
 * Protocol (stdio pipes, little-endian):
 *   ready line: {"ready":true,"engine":"meishe-beauty"}\n
 *   request:  u32 magic(0x4d534845), u32 width, u32 height, u32 len,
 *             f32 smooth, f32 whiten, f32 rosy,
 *             f32 reserved[6] (extended beauty fields, ignored by the
 *             firmware's basic Beauty effect) + len bytes NV21
 *   response: u32 status, u32 len + len bytes NV21 (or error text)
 *
 * The helper keeps the Meishe render core and its GL context alive across
 * frames; the broker stops it when the front stream closes.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <libgen.h>
#include <limits.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

typedef int32_t jint;
typedef int64_t jlong;
typedef int8_t jbyte;
typedef uint16_t jchar;
typedef int16_t jshort;
typedef int8_t jboolean;
typedef float jfloat;
typedef double jdouble;
typedef int32_t jsize;
typedef void *jobject;
typedef void *jclass;
typedef void *jmethodID;
typedef void *jfieldID;
typedef void *jstring;
typedef void *jarray;
typedef void *jbyteArray;
typedef void *jintArray;
typedef void *jobjectArray;
typedef void *jweak;
typedef void *jthrowable;

#define JNI_FALSE 0
#define JNI_TRUE 1
#define JNI_VERSION_1_6 0x00010006
#define JNI_OK 0
#define JNICALL

typedef struct { char *name; char *signature; void *fnPtr; } JNINativeMethod;

/* JNI function table indices (OpenJDK JNI 1.6 layout). */
enum {
    J_GetVersion = 4, J_FindClass = 6, J_Throw = 13, J_ThrowNew = 14,
    J_ExceptionOccurred = 15, J_ExceptionDescribe = 16, J_ExceptionClear = 17,
    J_PushLocalFrame = 19, J_PopLocalFrame = 20, J_NewGlobalRef = 21,
    J_DeleteGlobalRef = 22, J_DeleteLocalRef = 23, J_IsSameObject = 24,
    J_NewLocalRef = 25, J_EnsureLocalCapacity = 26, J_AllocObject = 27,
    J_NewObject = 28, J_NewObjectV = 29, J_NewObjectA = 30,
    J_GetObjectClass = 31, J_IsInstanceOf = 32, J_GetMethodID = 33,
    J_CallObjectMethod = 34, J_CallObjectMethodV = 35, J_CallObjectMethodA = 36,
    J_CallBooleanMethodV = 38, J_CallIntMethodV = 50, J_CallLongMethod = 52,
    J_CallLongMethodV = 53, J_CallLongMethodA = 54, J_CallVoidMethod = 61,
    J_CallVoidMethodV = 62, J_CallVoidMethodA = 63, J_GetFieldID = 94,
    J_GetObjectField = 95, J_GetBooleanField = 96, J_GetByteField = 97,
    J_GetCharField = 98, J_GetShortField = 99, J_GetIntField = 100,
    J_GetLongField = 101, J_GetFloatField = 102, J_GetDoubleField = 103,
    J_SetObjectField = 104, J_SetBooleanField = 105, J_SetByteField = 106,
    J_SetCharField = 107, J_SetShortField = 108, J_SetIntField = 109,
    J_SetLongField = 110, J_SetFloatField = 111, J_SetDoubleField = 112,
    J_GetStaticMethodID = 113, J_CallStaticObjectMethod = 114,
    J_CallStaticObjectMethodV = 115, J_CallStaticObjectMethodA = 116,
    J_CallStaticBooleanMethodV = 118, J_CallStaticIntMethodV = 130,
    J_CallStaticVoidMethodV = 142, J_GetStaticFieldID = 144,
    J_GetStaticObjectField = 145, J_GetStaticBooleanField = 146,
    J_GetStaticIntField = 150, J_GetStaticLongField = 151,
    J_GetStringLength = 164, J_GetStringChars = 165,
    J_ReleaseStringChars = 166, J_NewStringUTF = 167,
    J_GetStringUTFLength = 168, J_GetStringUTFChars = 169,
    J_ReleaseStringUTFChars = 170, J_GetArrayLength = 171,
    J_NewObjectArray = 172, J_GetObjectArrayElement = 173,
    J_SetObjectArrayElement = 174, J_NewByteArray = 176, J_NewIntArray = 179,
    J_GetByteArrayElements = 184, J_GetIntArrayElements = 187,
    J_ReleaseByteArrayElements = 192, J_ReleaseIntArrayElements = 195,
    J_GetByteArrayRegion = 200, J_GetIntArrayRegion = 203,
    J_SetByteArrayRegion = 208, J_SetIntArrayRegion = 211,
    J_RegisterNatives = 215, J_MonitorEnter = 217, J_MonitorExit = 218,
    J_GetJavaVM = 219, J_GetStringRegion = 220, J_GetStringUTFRegion = 221,
    J_NewWeakGlobalRef = 226, J_DeleteWeakGlobalRef = 227,
    J_ExceptionCheck = 228, J_NewDirectByteBuffer = 229,
    J_GetDirectBufferAddress = 230, J_GetDirectBufferCapacity = 231,
    J_NewString = 163
};

typedef struct FClass {
    char name[192];
    struct FClass *next;
} FClass;

typedef struct FVal {
    char name[80];
    int kind; /* 0 int/bool, 1 long, 2 float, 3 double, 4 object */
    jint i;
    jlong l;
    jfloat f;
    jdouble d;
    jobject o;
} FVal;

typedef struct FObj {
    FClass *cls;
    FVal fields[48];
    int nfields;
    int kind; /* 0 object, 1 byte[], 2 object[], 3 int[], 4 direct buffer */
    jsize len;
    void *data;
    int *ints;
    struct FObj **objs;
    void *direct_ptr;
    long long direct_cap;
    char *str;
    char *sb;
} FObj;

typedef struct FMethod {
    FClass *cls;
    char name[96];
    char sig[220];
    int is_static;
    struct FMethod *next;
} FMethod;

typedef struct FField {
    FClass *cls;
    char name[80];
    char sig[32];
    int is_static;
    struct FField *next;
} FField;

typedef struct Reg {
    const char *cls;
    const char *name;
    const char *sig;
    void *fn;
} Reg;

static void *g_tbl[240];
static void *g_vmtbl[8];
static void *g_env_cell;
static void *g_vm_cell;
static FClass *g_classes;
static FMethod *g_methods;
static FField *g_fields;
static Reg g_regs[512];
static int g_nregs;

static FObj g_context, g_asset_manager, g_pkg_mgr, g_pkg_info, g_app_info;
static FObj g_prefs, g_editor, g_file_cache, g_file_files, g_looper, g_sdk_obj;
static FObj g_str_cache_path, g_str_files_path, g_str_pkg_name;
static FObj g_str_manufacturer, g_str_model, g_str_empty;
static FObj g_frame_info, g_bytes_obj, g_effect_array, g_rational;
static FObj g_direct_obj;
static FObj *g_fx_obj;
static FObj *g_rc_obj;
static void *g_direct_buf;
static size_t g_direct_alloc;
static char g_home[PATH_MAX], g_cache[PATH_MAX], g_files[PATH_MAX];
static int g_proto_fd = 1;
static const char *g_ctx_cls = "com/meicam/effect/sdk/NvsEffectSdkContext";
static const char *g_effect_cls = "com/meicam/effect/sdk/NvsVideoEffect";
static void *g_lib_handle;
static jlong g_fx_long, g_rc_long;
static int g_render_ready;
static int g_fail_logged;

#define LOG_ERR(...) do { dprintf(2, __VA_ARGS__); } while (0)

static FClass *class_for(const char *name) {
    if (!name) name = "(null)";
    for (FClass *c = g_classes; c; c = c->next)
        if (!strcmp(c->name, name)) return c;
    FClass *c = calloc(1, sizeof(*c));
    snprintf(c->name, sizeof(c->name), "%s", name);
    c->next = g_classes;
    g_classes = c;
    return c;
}

static FObj *new_obj(FClass *cls) {
    FObj *o = calloc(1, sizeof(*o));
    o->cls = cls;
    return o;
}

static FObj *new_str_obj(const char *s) {
    FObj *o = calloc(1, sizeof(*o));
    o->cls = class_for("java/lang/String");
    o->str = strdup(s ? s : "");
    return o;
}

static void init_static_str(FObj *o, const char *s) {
    memset(o, 0, sizeof(*o));
    o->cls = class_for("java/lang/String");
    o->str = strdup(s ? s : "");
}

static FVal *find_val_obj(FObj *o, const char *name) {
    if (!o) return NULL;
    for (int i = 0; i < o->nfields; i++)
        if (!strcmp(o->fields[i].name, name)) return &o->fields[i];
    return NULL;
}

static FVal *ensure_val_obj(FObj *o, const char *name, int kind) {
    FVal *v = find_val_obj(o, name);
    if (v) return v;
    if (o->nfields >= 48) return NULL;
    v = &o->fields[o->nfields++];
    memset(v, 0, sizeof(*v));
    snprintf(v->name, sizeof(v->name), "%s", name);
    v->kind = kind;
    return v;
}

static void set_int_field(FObj *o, const char *name, jint i) {
    FVal *v = ensure_val_obj(o, name, 0); if (v) { v->kind = 0; v->i = i; }
}
static void set_bool_field(FObj *o, const char *name, int z) { set_int_field(o, name, z ? 1 : 0); }
static void set_long_field(FObj *o, const char *name, jlong l) {
    FVal *v = ensure_val_obj(o, name, 1); if (v) { v->kind = 1; v->l = l; }
}
static void set_obj_field(FObj *o, const char *name, jobject x) {
    FVal *v = ensure_val_obj(o, name, 4); if (v) { v->kind = 4; v->o = x; }
}
static jlong get_long_field(FObj *o, const char *name) {
    FVal *v = find_val_obj(o, name); return v ? v->l : 0;
}
static jint get_int_field(FObj *o, const char *name) {
    FVal *v = find_val_obj(o, name); return v ? v->i : 0;
}

static void *find_native(const char *cls, const char *name) {
    for (int i = 0; i < g_nregs; i++)
        if (!strcmp(g_regs[i].cls, cls) && !strcmp(g_regs[i].name, name)) return g_regs[i].fn;
    return NULL;
}

static void *stub_unknown(void *a, ...) {
    (void)a;
    return 0;
}

static jint JNICALL f_GetVersion(void *e) { (void)e; return JNI_VERSION_1_6; }
static jclass JNICALL f_FindClass(void *e, const char *name) {
    (void)e; return (jclass)class_for(name);
}
static jint JNICALL f_RegisterNatives(void *e, jclass c, const JNINativeMethod *m, jint n) {
    (void)e;
    FClass *cl = (FClass*)c;
    for (jint i = 0; i < n; i++) {
        if (g_nregs < 512) {
            g_regs[g_nregs].cls = cl ? cl->name : "";
            g_regs[g_nregs].name = m[i].name;
            g_regs[g_nregs].sig = m[i].signature;
            g_regs[g_nregs].fn = m[i].fnPtr;
            g_nregs++;
        }
    }
    return 0;
}

static FMethod *find_or_add_method(jclass c, const char *name, const char *sig, int is_static) {
    FClass *cl = (FClass*)c;
    for (FMethod *m = g_methods; m; m = m->next)
        if (m->cls == cl && !strcmp(m->name, name) && !strcmp(m->sig, sig) && m->is_static == is_static)
            return m;
    FMethod *m = calloc(1, sizeof(*m));
    m->cls = cl; m->is_static = is_static;
    snprintf(m->name, sizeof(m->name), "%s", name);
    snprintf(m->sig, sizeof(m->sig), "%s", sig);
    m->next = g_methods; g_methods = m;
    return m;
}

static FField *find_or_add_field(jclass c, const char *name, const char *sig, int is_static) {
    FClass *cl = (FClass*)c;
    for (FField *f = g_fields; f; f = f->next)
        if (f->cls == cl && !strcmp(f->name, name) && !strcmp(f->sig, sig) && f->is_static == is_static)
            return f;
    FField *f = calloc(1, sizeof(*f));
    f->cls = cl; f->is_static = is_static;
    snprintf(f->name, sizeof(f->name), "%s", name);
    snprintf(f->sig, sizeof(f->sig), "%s", sig);
    f->next = g_fields; g_fields = f;
    return f;
}

static jmethodID JNICALL f_GetMethodID(void *e, jclass c, const char *name, const char *sig) {
    (void)e; return (jmethodID)find_or_add_method(c, name, sig, 0);
}
static jmethodID JNICALL f_GetStaticMethodID(void *e, jclass c, const char *name, const char *sig) {
    (void)e; return (jmethodID)find_or_add_method(c, name, sig, 1);
}
static jfieldID JNICALL f_GetFieldID(void *e, jclass c, const char *name, const char *sig) {
    (void)e; return (jfieldID)find_or_add_field(c, name, sig, 0);
}
static jfieldID JNICALL f_GetStaticFieldID(void *e, jclass c, const char *name, const char *sig) {
    (void)e; return (jfieldID)find_or_add_field(c, name, sig, 1);
}
static jobject JNICALL f_NewGlobalRef(void *e, jobject o) { (void)e; return o; }
static void JNICALL f_DeleteGlobalRef(void *e, jobject o) { (void)e; (void)o; }
static jobject JNICALL f_NewWeakGlobalRef(void *e, jobject o) { (void)e; return o; }
static void JNICALL f_DeleteWeakGlobalRef(void *e, jweak o) { (void)e; (void)o; }
static jobject JNICALL f_NewLocalRef(void *e, jobject o) { (void)e; return o; }
static void JNICALL f_DeleteLocalRef(void *e, jobject o) { (void)e; (void)o; }
static jboolean JNICALL f_IsSameObject(void *e, jobject a, jobject b) { (void)e; return a == b; }
static jclass JNICALL f_GetObjectClass(void *e, jobject o) {
    (void)e;
    FObj *x = (FObj*)o;
    return (jclass)(x && x->cls ? x->cls : class_for("java/lang/Object"));
}
static jobject JNICALL f_AllocObject(void *e, jclass c) { (void)e; return (jobject)new_obj((FClass*)c); }
static jobject JNICALL f_NewObject(void *e, jclass c, jmethodID m, ...) {
    (void)e; (void)m; return (jobject)new_obj((FClass*)c);
}
static jobject JNICALL f_NewObjectV(void *e, jclass c, jmethodID m, va_list ap) {
    (void)e; (void)m; (void)ap; return (jobject)new_obj((FClass*)c);
}
static jobject JNICALL f_NewObjectA(void *e, jclass c, jmethodID m, const void *args) {
    (void)e; (void)m; (void)args; return (jobject)new_obj((FClass*)c);
}

static jint JNICALL f_GetIntField(void *e, jobject o, jfieldID f) { (void)e; return get_int_field((FObj*)o, ((FField*)f)->name); }
static void JNICALL f_SetIntField(void *e, jobject o, jfieldID f, jint v) { (void)e; set_int_field((FObj*)o, ((FField*)f)->name, v); }
static jlong JNICALL f_GetLongField(void *e, jobject o, jfieldID f) { (void)e; return get_long_field((FObj*)o, ((FField*)f)->name); }
static void JNICALL f_SetLongField(void *e, jobject o, jfieldID f, jlong v) { (void)e; set_long_field((FObj*)o, ((FField*)f)->name, v); }
static jboolean JNICALL f_GetBooleanField(void *e, jobject o, jfieldID f) { (void)e; return get_int_field((FObj*)o, ((FField*)f)->name) ? JNI_TRUE : JNI_FALSE; }
static void JNICALL f_SetBooleanField(void *e, jobject o, jfieldID f, jboolean v) { (void)e; set_bool_field((FObj*)o, ((FField*)f)->name, v); }
static jfloat JNICALL f_GetFloatField(void *e, jobject o, jfieldID f) {
    (void)e; FVal *v = find_val_obj((FObj*)o, ((FField*)f)->name); return v ? v->f : 0;
}
static void JNICALL f_SetFloatField(void *e, jobject o, jfieldID f, jfloat v) {
    (void)e; FVal *x = ensure_val_obj((FObj*)o, ((FField*)f)->name, 2); if (x) { x->kind = 2; x->f = v; }
}
static jdouble JNICALL f_GetDoubleField(void *e, jobject o, jfieldID f) {
    (void)e; FVal *v = find_val_obj((FObj*)o, ((FField*)f)->name); return v ? v->d : 0;
}
static void JNICALL f_SetDoubleField(void *e, jobject o, jfieldID f, jdouble v) {
    (void)e; FVal *x = ensure_val_obj((FObj*)o, ((FField*)f)->name, 3); if (x) { x->kind = 3; x->d = v; }
}
static jobject JNICALL f_GetObjectField(void *e, jobject o, jfieldID f) {
    (void)e; FVal *v = find_val_obj((FObj*)o, ((FField*)f)->name); return v ? v->o : NULL;
}
static void JNICALL f_SetObjectField(void *e, jobject o, jfieldID f, jobject v) {
    (void)e; set_obj_field((FObj*)o, ((FField*)f)->name, v);
}
static jbyte JNICALL f_GetByteField(void *e, jobject o, jfieldID f) { (void)e; return (jbyte)get_int_field((FObj*)o, ((FField*)f)->name); }
static void JNICALL f_SetByteField(void *e, jobject o, jfieldID f, jbyte v) { (void)e; set_int_field((FObj*)o, ((FField*)f)->name, v); }
static jshort JNICALL f_GetShortField(void *e, jobject o, jfieldID f) { (void)e; return (jshort)get_int_field((FObj*)o, ((FField*)f)->name); }
static void JNICALL f_SetShortField(void *e, jobject o, jfieldID f, jshort v) { (void)e; set_int_field((FObj*)o, ((FField*)f)->name, v); }
static jchar JNICALL f_GetCharField(void *e, jobject o, jfieldID f) { (void)e; return (jchar)get_int_field((FObj*)o, ((FField*)f)->name); }
static void JNICALL f_SetCharField(void *e, jobject o, jfieldID f, jchar v) { (void)e; set_int_field((FObj*)o, ((FField*)f)->name, v); }

static jint JNICALL f_GetStaticIntField(void *e, jclass c, jfieldID f) {
    (void)e; (void)c;
    FField *fld = (FField*)f;
    if (fld && !strcmp(fld->name, "SDK_INT")) return 27;
    return 0;
}
static jboolean JNICALL f_GetStaticBooleanField(void *e, jclass c, jfieldID f) { (void)e; (void)c; (void)f; return 0; }
static jlong JNICALL f_GetStaticLongField(void *e, jclass c, jfieldID f) { (void)e; (void)c; (void)f; return 0; }
static jobject JNICALL f_GetStaticObjectField(void *e, jclass c, jfieldID f) {
    (void)e; (void)c;
    FField *fld = (FField*)f;
    if (!fld) return NULL;
    if (!strcmp(fld->name, "MANUFACTURER")) return &g_str_manufacturer;
    if (!strcmp(fld->name, "MODEL")) return &g_str_model;
    return NULL;
}

static jstring JNICALL f_NewStringUTF(void *e, const char *s) {
    (void)e; return (jstring)new_str_obj(s);
}
static const char *JNICALL f_GetStringUTFChars(void *e, jstring s, jboolean *isCopy) {
    (void)e; if (isCopy) *isCopy = JNI_FALSE;
    FObj *o = (FObj*)s; return (o && o->str) ? o->str : "";
}
static void JNICALL f_ReleaseStringUTFChars(void *e, jstring s, const char *c) { (void)e; (void)s; (void)c; }
static jsize JNICALL f_GetStringUTFLength(void *e, jstring s) {
    (void)e; FObj *o = (FObj*)s; return (o && o->str) ? (jsize)strlen(o->str) : 0;
}

static jchar *utf8_to_jchar(const char *s, jsize *outlen) {
    if (!s) s = "";
    size_t n = strlen(s);
    jchar *buf = calloc(n + 1, sizeof(jchar));
    jsize k = 0;
    for (size_t i = 0; i < n;) {
        unsigned char c = (unsigned char)s[i];
        uint32_t cp;
        if (c < 0x80) { cp = c; i++; }
        else if ((c & 0xe0) == 0xc0 && i + 1 < n) { cp = ((c & 0x1f) << 6) | (s[i+1] & 0x3f); i += 2; }
        else if ((c & 0xf0) == 0xe0 && i + 2 < n) { cp = ((c & 0x0f) << 12) | ((s[i+1] & 0x3f) << 6) | (s[i+2] & 0x3f); i += 3; }
        else if ((c & 0xf8) == 0xf0 && i + 3 < n) { cp = ((c & 0x07) << 18) | ((s[i+1] & 0x3f) << 12) | ((s[i+2] & 0x3f) << 6) | (s[i+3] & 0x3f); i += 4; }
        else { cp = '?'; i++; }
        if (cp <= 0xffff) buf[k++] = (jchar)cp;
        else { cp -= 0x10000; buf[k++] = (jchar)(0xd800 + (cp >> 10)); buf[k++] = (jchar)(0xdc00 + (cp & 0x3ff)); }
    }
    *outlen = k;
    return buf;
}
static jsize JNICALL f_GetStringLength(void *e, jstring s) {
    (void)e; FObj *o = (FObj*)s;
    jsize n = 0; jchar *b = utf8_to_jchar(o && o->str ? o->str : "", &n); free(b); return n;
}
static const jchar *JNICALL f_GetStringChars(void *e, jstring s, jboolean *isCopy) {
    (void)e; if (isCopy) *isCopy = JNI_TRUE;
    FObj *o = (FObj*)s; jsize n = 0; return utf8_to_jchar(o && o->str ? o->str : "", &n);
}
static void JNICALL f_ReleaseStringChars(void *e, jstring s, const jchar *chars) { (void)e; (void)s; free((void*)chars); }
static void JNICALL f_GetStringRegion(void *e, jstring s, jsize start, jsize len, jchar *buf) {
    (void)e; FObj *o = (FObj*)s; jsize n = 0; jchar *b = utf8_to_jchar(o && o->str ? o->str : "", &n);
    if (start < 0) start = 0;
    for (jsize i = 0; i < len; i++) buf[i] = (start + i < n) ? b[start + i] : 0;
    free(b);
}
static void JNICALL f_GetStringUTFRegion(void *e, jstring s, jsize start, jsize len, char *buf) {
    (void)e; FObj *o = (FObj*)s; const char *str = o && o->str ? o->str : "";
    jsize n = (jsize)strlen(str);
    if (start < 0) start = 0;
    for (jsize i = 0; i < len; i++) buf[i] = (start + i < n) ? str[start + i] : 0;
}
static jstring JNICALL f_NewString(void *e, const jchar *chars, jsize len) {
    (void)e;
    char *buf = calloc((size_t)len * 4 + 1, 1); size_t k = 0;
    for (jsize i = 0; i < len; i++) {
        uint32_t c = chars[i];
        if (c < 0x80) buf[k++] = (char)c;
        else if (c < 0x800) { buf[k++] = (char)(0xc0 | (c >> 6)); buf[k++] = (char)(0x80 | (c & 0x3f)); }
        else { buf[k++] = (char)(0xe0 | (c >> 12)); buf[k++] = (char)(0x80 | ((c >> 6) & 0x3f)); buf[k++] = (char)(0x80 | (c & 0x3f)); }
    }
    FObj *o = new_str_obj(buf); free(buf); return (jstring)o;
}

static jsize JNICALL f_GetArrayLength(void *e, jarray a) { (void)e; FObj *o = (FObj*)a; return o ? o->len : 0; }
static jobjectArray JNICALL f_NewObjectArray(void *e, jsize len, jclass c, jobject init) {
    (void)e;
    FObj *o = new_obj((FClass*)c);
    o->kind = 2; o->len = len; o->objs = calloc((size_t)(len > 0 ? len : 1), sizeof(FObj*));
    for (jsize i = 0; i < len; i++) o->objs[i] = (FObj*)init;
    return (jobjectArray)o;
}
static jobject JNICALL f_GetObjectArrayElement(void *e, jobjectArray a, jsize i) {
    (void)e; FObj *o = (FObj*)a; if (!o || i < 0 || i >= o->len) return NULL; return (jobject)o->objs[i];
}
static void JNICALL f_SetObjectArrayElement(void *e, jobjectArray a, jsize i, jobject v) {
    (void)e; FObj *o = (FObj*)a; if (o && i >= 0 && i < o->len) o->objs[i] = (FObj*)v;
}
static jbyteArray JNICALL f_NewByteArray(void *e, jsize len) {
    (void)e;
    FObj *o = new_obj(class_for("[B"));
    o->kind = 1; o->len = len; o->data = calloc((size_t)(len > 0 ? len : 1), 1);
    return (jbyteArray)o;
}
static jbyte *JNICALL f_GetByteArrayElements(void *e, jbyteArray a, jboolean *isCopy) {
    (void)e; if (isCopy) *isCopy = JNI_TRUE; FObj *o = (FObj*)a; return o ? (jbyte*)o->data : NULL;
}
static void JNICALL f_ReleaseByteArrayElements(void *e, jbyteArray a, jbyte *p, jint mode) { (void)e; (void)a; (void)p; (void)mode; }
static void JNICALL f_GetByteArrayRegion(void *e, jbyteArray a, jsize start, jsize len, jbyte *buf) {
    (void)e; FObj *o = (FObj*)a; if (o && o->data && start >= 0 && start + len <= o->len) memcpy(buf, (char*)o->data + start, (size_t)len);
}
static void JNICALL f_SetByteArrayRegion(void *e, jbyteArray a, jsize start, jsize len, const jbyte *buf) {
    (void)e; FObj *o = (FObj*)a; if (o && o->data && start >= 0 && start + len <= o->len) memcpy((char*)o->data + start, buf, (size_t)len);
}
static jintArray JNICALL f_NewIntArray(void *e, jsize len) {
    (void)e;
    FObj *o = new_obj(class_for("[I")); o->kind = 3; o->len = len;
    o->ints = calloc((size_t)(len > 0 ? len : 1), sizeof(int));
    return (jintArray)o;
}
static jint *JNICALL f_GetIntArrayElements(void *e, jintArray a, jboolean *isCopy) {
    (void)e; if (isCopy) *isCopy = JNI_TRUE; FObj *o = (FObj*)a; return o ? o->ints : NULL;
}
static void JNICALL f_ReleaseIntArrayElements(void *e, jintArray a, jint *p, jint mode) { (void)e; (void)a; (void)p; (void)mode; }
static void JNICALL f_GetIntArrayRegion(void *e, jintArray a, jsize start, jsize len, jint *buf) {
    (void)e; FObj *o = (FObj*)a; if (o && o->ints && start >= 0 && start + len <= o->len) memcpy(buf, o->ints + start, (size_t)len * sizeof(jint));
}
static void JNICALL f_SetIntArrayRegion(void *e, jintArray a, jsize start, jsize len, const jint *buf) {
    (void)e; FObj *o = (FObj*)a; if (o && o->ints && start >= 0 && start + len <= o->len) memcpy(o->ints + start, buf, (size_t)len * sizeof(jint));
}
static jobject JNICALL f_NewDirectByteBuffer(void *e, void *addr, jlong capacity) {
    (void)e;
    FObj *o = new_obj(class_for("java/nio/ByteBuffer"));
    o->kind = 4; o->direct_ptr = addr; o->direct_cap = capacity;
    return (jobject)o;
}
static void *JNICALL f_GetDirectBufferAddress(void *e, jobject b) {
    (void)e; FObj *o = (FObj*)b; return (o && o->kind == 4) ? o->direct_ptr : NULL;
}
static jlong JNICALL f_GetDirectBufferCapacity(void *e, jobject b) {
    (void)e; FObj *o = (FObj*)b; return (o && o->kind == 4) ? o->direct_cap : -1;
}
static jint JNICALL f_GetJavaVM(void *e, void **vm) {
    (void)e; if (vm) *vm = &g_vm_cell; return JNI_OK;
}

static jboolean JNICALL f_ExceptionCheck(void *e) { (void)e; return JNI_FALSE; }
static jthrowable JNICALL f_ExceptionOccurred(void *e) { (void)e; return NULL; }
static void JNICALL f_ExceptionClear(void *e) { (void)e; }
static void JNICALL f_ExceptionDescribe(void *e) { (void)e; }
static jint JNICALL f_Throw(void *e, jthrowable t) { (void)e; (void)t; return 0; }
static jint JNICALL f_ThrowNew(void *e, jclass c, const char *msg) {
    (void)e;
    FClass *cl = (FClass*)c;
    LOG_ERR("[meishe] JNI ThrowNew %s: %s\n", cl ? cl->name : "?", msg ? msg : "");
    return 0;
}
static jint JNICALL f_PushLocalFrame(void *e, jint cap) { (void)e; (void)cap; return 0; }
static jobject JNICALL f_PopLocalFrame(void *e, jobject r) { (void)e; return r; }
static jint JNICALL f_EnsureLocalCapacity(void *e, jint cap) { (void)e; (void)cap; return 0; }
static jint JNICALL f_MonitorEnter(void *e, jobject o) { (void)e; (void)o; return 0; }
static jint JNICALL f_MonitorExit(void *e, jobject o) { (void)e; (void)o; return 0; }

/* Java-object callbacks needed by MeisheEffect initialization and runtime. */
static FObj *g_current_ctx = &g_context;

static jobject dispatch_call(FMethod *m, jobject self, int with_args, va_list *ap) {
    const char *name = m->name;
    if (!strcmp(name, "setInternalObject")) {
        jlong v = with_args ? va_arg(*ap, jlong) : 0;
        if (self) set_long_field((FObj*)self, "m_internalObject", v);
        return NULL;
    }
    if (!strcmp(name, "getInternalObject")) {
        jlong v = self ? get_long_field((FObj*)self, "m_internalObject") : 0;
        return (jobject)(intptr_t)v;
    }
    if (!strcmp(name, "setContextInterface")) {
        jlong v = with_args ? va_arg(*ap, jlong) : 0;
        if (self) set_long_field((FObj*)self, "m_contextInterface", v);
        return NULL;
    }
    if (!strcmp(name, "getContextInterface")) {
        jlong v = self ? get_long_field((FObj*)self, "m_contextInterface") : 0;
        return (jobject)(intptr_t)v;
    }
    if (!strcmp(name, "getApplicationContext")) return (jobject)&g_context;
    if (!strcmp(name, "getCacheDir")) return (jobject)&g_file_cache;
    if (!strcmp(name, "getFilesDir")) return (jobject)&g_file_files;
    if (!strcmp(name, "getExternalStorageDirectory")) return (jobject)&g_file_cache;
    if (!strcmp(name, "getAbsolutePath")) {
        FObj *o = (FObj*)self;
        if (o == &g_file_cache) return (jobject)&g_str_cache_path;
        if (o == &g_file_files) return (jobject)&g_str_files_path;
        return (jobject)&g_str_cache_path;
    }
    if (!strcmp(name, "toString")) {
        FObj *o = (FObj*)self;
        if (o && o->sb) return (jobject)new_str_obj(o->sb);
        if (o && o->str) return (jobject)o;
        return (jobject)&g_str_empty;
    }
    if (!strcmp(name, "getPackageName")) return (jobject)&g_str_pkg_name;
    if (!strcmp(name, "getPackageManager")) return (jobject)&g_pkg_mgr;
    if (!strcmp(name, "getPackageInfo")) return (jobject)&g_pkg_info;
    if (!strcmp(name, "getApplicationInfo")) return (jobject)&g_app_info;
    if (!strcmp(name, "getAssets")) return (jobject)&g_asset_manager;
    if (!strcmp(name, "getClassLoader")) return (jobject)new_obj(class_for("java/lang/ClassLoader"));
    if (!strcmp(name, "getMainLooper")) return (jobject)&g_looper;
    if (!strcmp(name, "getDefaultSharedPreferences")) return (jobject)&g_prefs;
    if (!strcmp(name, "loadClass")) {
        jobject arg = with_args ? va_arg(*ap, jobject) : NULL;
        const char *cn = (arg && ((FObj*)arg)->str) ? ((FObj*)arg)->str : "?";
        return (jobject)class_for(cn);
    }
    if (!strcmp(name, "getString")) {
        jobject k = with_args ? va_arg(*ap, jobject) : NULL;
        jobject d = with_args ? va_arg(*ap, jobject) : NULL;
        (void)k;
        return d;
    }
    if (!strcmp(name, "getBoolean")) {
        jobject k = with_args ? va_arg(*ap, jobject) : NULL;
        int d = with_args ? va_arg(*ap, int) : 0;
        (void)k; return (jobject)(intptr_t)d;
    }
    if (!strcmp(name, "getInt")) {
        jobject k = with_args ? va_arg(*ap, jobject) : NULL;
        int d = with_args ? va_arg(*ap, int) : 0;
        (void)k; return (jobject)(intptr_t)d;
    }
    if (!strcmp(name, "getLong")) {
        jobject k = with_args ? va_arg(*ap, jobject) : NULL;
        long long d = with_args ? va_arg(*ap, long long) : 0;
        (void)k; return (jobject)(intptr_t)d;
    }
    if (!strcmp(name, "edit")) return (jobject)&g_editor;
    if (!strcmp(name, "putString") || !strcmp(name, "putBoolean") || !strcmp(name, "putInt") ||
        !strcmp(name, "putLong") || !strcmp(name, "putFloat") || !strcmp(name, "remove")) {
        if (with_args) { (void)va_arg(*ap, jobject); (void)va_arg(*ap, intptr_t); }
        return self;
    }
    if (!strcmp(name, "commit")) return (jobject)(intptr_t)1;
    if (!strcmp(name, "apply")) return NULL;
    if (!strcmp(name, "contains")) {
        if (with_args) (void)va_arg(*ap, jobject);
        return (jobject)(intptr_t)0;
    }
    if (!strcmp(name, "allocateDirect")) {
        jint cap = with_args ? va_arg(*ap, jint) : 0;
        if (cap < 0) return NULL;
        size_t need = (size_t)cap;
        if (need > g_direct_alloc) {
            void *p = realloc(g_direct_buf, need);
            if (!p) return NULL;
            g_direct_buf = p; g_direct_alloc = need;
        }
        g_direct_obj.kind = 4;
        g_direct_obj.cls = class_for("java/nio/ByteBuffer");
        g_direct_obj.direct_ptr = g_direct_buf;
        g_direct_obj.direct_cap = cap;
        return (jobject)&g_direct_obj;
    }
    if (!strcmp(name, "append")) {
        FObj *o = (FObj*)self;
        jobject arg = with_args ? va_arg(*ap, jobject) : NULL;
        const char *s = (arg && ((FObj*)arg)->str) ? ((FObj*)arg)->str : "";
        if (!o) return self;
        size_t old = o->sb ? strlen(o->sb) : 0, add = strlen(s);
        char *ns = malloc(old + add + 1);
        if (ns) {
            if (o->sb) { memcpy(ns, o->sb, old); free(o->sb); }
            memcpy(ns + old, s, add + 1); o->sb = ns;
        }
        return self;
    }
    if (!strcmp(name, "getDefault")) return (jobject)new_str_obj("CN");
    if (!strcmp(name, "getFilesDir") || !strcmp(name, "getCacheDir")) return (jobject)&g_file_cache;
    /* Any callback we do not need: return null rather than crash. */
    return NULL;
}

static jobject JNICALL f_CallObjectMethod(void *e, jobject o, jmethodID m, ...) {
    (void)e; va_list ap; va_start(ap, m);
    jobject r = dispatch_call((FMethod*)m, o, 1, &ap);
    va_end(ap); return r;
}
static jobject JNICALL f_CallObjectMethodV(void *e, jobject o, jmethodID m, va_list ap) {
    (void)e; va_list copy; va_copy(copy, ap);
    jobject r = dispatch_call((FMethod*)m, o, 1, &copy);
    va_end(copy); return r;
}
static jobject JNICALL f_CallObjectMethodA(void *e, jobject o, jmethodID m, const void *args) {
    (void)e; (void)args; return dispatch_call((FMethod*)m, o, 0, NULL);
}
static jobject JNICALL f_CallStaticObjectMethod(void *e, jclass c, jmethodID m, ...) {
    (void)e; (void)c; va_list ap; va_start(ap, m);
    jobject r = dispatch_call((FMethod*)m, NULL, 1, &ap);
    va_end(ap); return r;
}
static jobject JNICALL f_CallStaticObjectMethodV(void *e, jclass c, jmethodID m, va_list ap) {
    (void)e; (void)c; va_list copy; va_copy(copy, ap);
    jobject r = dispatch_call((FMethod*)m, NULL, 1, &copy);
    va_end(copy); return r;
}
static jobject JNICALL f_CallStaticObjectMethodA(void *e, jclass c, jmethodID m, const void *args) {
    (void)e; (void)c; (void)args; return dispatch_call((FMethod*)m, NULL, 0, NULL);
}
static jboolean JNICALL f_CallBooleanMethodV(void *e, jobject o, jmethodID m, va_list ap) { (void)e; (void)o; (void)m; (void)ap; return 0; }
static jboolean JNICALL f_CallStaticBooleanMethodV(void *e, jclass c, jmethodID m, va_list ap) { (void)e; (void)c; (void)m; (void)ap; return 0; }
static jint JNICALL f_CallIntMethodV(void *e, jobject o, jmethodID m, va_list ap) { (void)e; (void)o; (void)m; (void)ap; return 0; }
static jint JNICALL f_CallStaticIntMethodV(void *e, jclass c, jmethodID m, va_list ap) { (void)e; (void)c; (void)m; (void)ap; return 0; }
static jlong JNICALL f_CallLongMethod(void *e, jobject o, jmethodID m, ...) { (void)e; (void)m; return 0; }
static jlong JNICALL f_CallLongMethodV(void *e, jobject o, jmethodID m, va_list ap) {
    (void)e; (void)ap;
    FMethod *mm = (FMethod*)m;
    if (!strcmp(mm->name, "getInternalObject")) return get_long_field((FObj*)o, "m_internalObject");
    if (!strcmp(mm->name, "getContextInterface")) return get_long_field((FObj*)o, "m_contextInterface");
    return 0;
}
static jlong JNICALL f_CallLongMethodA(void *e, jobject o, jmethodID m, const void *args) {
    (void)e; (void)args; FMethod *mm = (FMethod*)m;
    if (!strcmp(mm->name, "getInternalObject")) return get_long_field((FObj*)o, "m_internalObject");
    if (!strcmp(mm->name, "getContextInterface")) return get_long_field((FObj*)o, "m_contextInterface");
    return 0;
}
static void JNICALL f_CallVoidMethod(void *e, jobject o, jmethodID m, ...) {
    (void)e; FMethod *mm = (FMethod*)m;
    if (!strcmp(mm->name, "setInternalObject") || !strcmp(mm->name, "setContextInterface")) {
        va_list ap; va_start(ap, m); dispatch_call(mm, o, 1, &ap); va_end(ap);
    }
}
static void JNICALL f_CallVoidMethodV(void *e, jobject o, jmethodID m, va_list ap) {
    (void)e; va_list copy; va_copy(copy, ap);
    dispatch_call((FMethod*)m, o, 1, &copy);
    va_end(copy);
}
static void JNICALL f_CallVoidMethodA(void *e, jobject o, jmethodID m, const void *args) {
    (void)e; (void)args; dispatch_call((FMethod*)m, o, 0, NULL);
}
static void JNICALL f_CallStaticVoidMethodV(void *e, jclass c, jmethodID m, va_list ap) {
    (void)e; (void)c; va_list copy; va_copy(copy, ap);
    dispatch_call((FMethod*)m, NULL, 1, &copy);
    va_end(copy);
}

static void init_jni(void) {
    for (size_t i = 0; i < sizeof(g_tbl) / sizeof(g_tbl[0]); i++) g_tbl[i] = (void*)stub_unknown;
    for (size_t i = 0; i < sizeof(g_vmtbl) / sizeof(g_vmtbl[0]); i++) g_vmtbl[i] = (void*)stub_unknown;
    g_tbl[J_GetVersion] = (void*)f_GetVersion;
    g_tbl[J_FindClass] = (void*)f_FindClass;
    g_tbl[J_RegisterNatives] = (void*)f_RegisterNatives;
    g_tbl[J_GetMethodID] = (void*)f_GetMethodID;
    g_tbl[J_GetStaticMethodID] = (void*)f_GetStaticMethodID;
    g_tbl[J_GetFieldID] = (void*)f_GetFieldID;
    g_tbl[J_GetStaticFieldID] = (void*)f_GetStaticFieldID;
    g_tbl[J_NewGlobalRef] = (void*)f_NewGlobalRef;
    g_tbl[J_DeleteGlobalRef] = (void*)f_DeleteGlobalRef;
    g_tbl[J_NewWeakGlobalRef] = (void*)f_NewWeakGlobalRef;
    g_tbl[J_DeleteWeakGlobalRef] = (void*)f_DeleteWeakGlobalRef;
    g_tbl[J_NewLocalRef] = (void*)f_NewLocalRef;
    g_tbl[J_DeleteLocalRef] = (void*)f_DeleteLocalRef;
    g_tbl[J_IsSameObject] = (void*)f_IsSameObject;
    g_tbl[J_GetObjectClass] = (void*)f_GetObjectClass;
    g_tbl[J_AllocObject] = (void*)f_AllocObject;
    g_tbl[J_NewObject] = (void*)f_NewObject;
    g_tbl[J_NewObjectV] = (void*)f_NewObjectV;
    g_tbl[J_NewObjectA] = (void*)f_NewObjectA;
    g_tbl[J_GetIntField] = (void*)f_GetIntField;
    g_tbl[J_SetIntField] = (void*)f_SetIntField;
    g_tbl[J_GetLongField] = (void*)f_GetLongField;
    g_tbl[J_SetLongField] = (void*)f_SetLongField;
    g_tbl[J_GetBooleanField] = (void*)f_GetBooleanField;
    g_tbl[J_SetBooleanField] = (void*)f_SetBooleanField;
    g_tbl[J_GetFloatField] = (void*)f_GetFloatField;
    g_tbl[J_SetFloatField] = (void*)f_SetFloatField;
    g_tbl[J_GetDoubleField] = (void*)f_GetDoubleField;
    g_tbl[J_SetDoubleField] = (void*)f_SetDoubleField;
    g_tbl[J_GetObjectField] = (void*)f_GetObjectField;
    g_tbl[J_SetObjectField] = (void*)f_SetObjectField;
    g_tbl[J_GetByteField] = (void*)f_GetByteField;
    g_tbl[J_SetByteField] = (void*)f_SetByteField;
    g_tbl[J_GetShortField] = (void*)f_GetShortField;
    g_tbl[J_SetShortField] = (void*)f_SetShortField;
    g_tbl[J_GetCharField] = (void*)f_GetCharField;
    g_tbl[J_SetCharField] = (void*)f_SetCharField;
    g_tbl[J_GetStaticIntField] = (void*)f_GetStaticIntField;
    g_tbl[J_GetStaticBooleanField] = (void*)f_GetStaticBooleanField;
    g_tbl[J_GetStaticLongField] = (void*)f_GetStaticLongField;
    g_tbl[J_GetStaticObjectField] = (void*)f_GetStaticObjectField;
    g_tbl[J_NewStringUTF] = (void*)f_NewStringUTF;
    g_tbl[J_GetStringUTFChars] = (void*)f_GetStringUTFChars;
    g_tbl[J_ReleaseStringUTFChars] = (void*)f_ReleaseStringUTFChars;
    g_tbl[J_GetStringUTFLength] = (void*)f_GetStringUTFLength;
    g_tbl[J_GetStringLength] = (void*)f_GetStringLength;
    g_tbl[J_GetStringChars] = (void*)f_GetStringChars;
    g_tbl[J_ReleaseStringChars] = (void*)f_ReleaseStringChars;
    g_tbl[J_GetStringRegion] = (void*)f_GetStringRegion;
    g_tbl[J_GetStringUTFRegion] = (void*)f_GetStringUTFRegion;
    g_tbl[J_NewString] = (void*)f_NewString;
    g_tbl[J_CallObjectMethod] = (void*)f_CallObjectMethod;
    g_tbl[J_CallObjectMethodV] = (void*)f_CallObjectMethodV;
    g_tbl[J_CallObjectMethodA] = (void*)f_CallObjectMethodA;
    g_tbl[J_CallStaticObjectMethod] = (void*)f_CallStaticObjectMethod;
    g_tbl[J_CallStaticObjectMethodV] = (void*)f_CallStaticObjectMethodV;
    g_tbl[J_CallStaticObjectMethodA] = (void*)f_CallStaticObjectMethodA;
    g_tbl[J_CallBooleanMethodV] = (void*)f_CallBooleanMethodV;
    g_tbl[J_CallStaticBooleanMethodV] = (void*)f_CallStaticBooleanMethodV;
    g_tbl[J_CallIntMethodV] = (void*)f_CallIntMethodV;
    g_tbl[J_CallStaticIntMethodV] = (void*)f_CallStaticIntMethodV;
    g_tbl[J_CallLongMethod] = (void*)f_CallLongMethod;
    g_tbl[J_CallLongMethodV] = (void*)f_CallLongMethodV;
    g_tbl[J_CallLongMethodA] = (void*)f_CallLongMethodA;
    g_tbl[J_CallVoidMethod] = (void*)f_CallVoidMethod;
    g_tbl[J_CallVoidMethodV] = (void*)f_CallVoidMethodV;
    g_tbl[J_CallVoidMethodA] = (void*)f_CallVoidMethodA;
    g_tbl[J_CallStaticVoidMethodV] = (void*)f_CallStaticVoidMethodV;
    g_tbl[J_ExceptionCheck] = (void*)f_ExceptionCheck;
    g_tbl[J_ExceptionOccurred] = (void*)f_ExceptionOccurred;
    g_tbl[J_ExceptionClear] = (void*)f_ExceptionClear;
    g_tbl[J_ExceptionDescribe] = (void*)f_ExceptionDescribe;
    g_tbl[J_Throw] = (void*)f_Throw;
    g_tbl[J_ThrowNew] = (void*)f_ThrowNew;
    g_tbl[J_PushLocalFrame] = (void*)f_PushLocalFrame;
    g_tbl[J_PopLocalFrame] = (void*)f_PopLocalFrame;
    g_tbl[J_EnsureLocalCapacity] = (void*)f_EnsureLocalCapacity;
    g_tbl[J_MonitorEnter] = (void*)f_MonitorEnter;
    g_tbl[J_MonitorExit] = (void*)f_MonitorExit;
    g_tbl[J_GetArrayLength] = (void*)f_GetArrayLength;
    g_tbl[J_NewObjectArray] = (void*)f_NewObjectArray;
    g_tbl[J_GetObjectArrayElement] = (void*)f_GetObjectArrayElement;
    g_tbl[J_SetObjectArrayElement] = (void*)f_SetObjectArrayElement;
    g_tbl[J_NewByteArray] = (void*)f_NewByteArray;
    g_tbl[J_GetByteArrayElements] = (void*)f_GetByteArrayElements;
    g_tbl[J_ReleaseByteArrayElements] = (void*)f_ReleaseByteArrayElements;
    g_tbl[J_GetByteArrayRegion] = (void*)f_GetByteArrayRegion;
    g_tbl[J_SetByteArrayRegion] = (void*)f_SetByteArrayRegion;
    g_tbl[J_NewIntArray] = (void*)f_NewIntArray;
    g_tbl[J_GetIntArrayElements] = (void*)f_GetIntArrayElements;
    g_tbl[J_ReleaseIntArrayElements] = (void*)f_ReleaseIntArrayElements;
    g_tbl[J_GetIntArrayRegion] = (void*)f_GetIntArrayRegion;
    g_tbl[J_SetIntArrayRegion] = (void*)f_SetIntArrayRegion;
    g_tbl[J_NewDirectByteBuffer] = (void*)f_NewDirectByteBuffer;
    g_tbl[J_GetDirectBufferAddress] = (void*)f_GetDirectBufferAddress;
    g_tbl[J_GetDirectBufferCapacity] = (void*)f_GetDirectBufferCapacity;
    g_tbl[J_GetJavaVM] = (void*)f_GetJavaVM;
    g_env_cell = &g_tbl[0];
    g_vmtbl[6] = NULL; /* filled after vm_GetEnv declaration */
}

static jint JNICALL vm_GetEnv(void *vm, void **penv, jint version) {
    (void)vm; (void)version;
    *penv = &g_env_cell;
    return JNI_OK;
}

typedef jboolean (JNICALL *fn_initjni)(void*, jclass, jobject);
typedef void (JNICALL *fn_setam)(void*, jclass, jobject);
typedef void (JNICALL *fn_setint)(void*, jclass, jint);
typedef void (JNICALL *fn_setbool)(void*, jclass, jboolean);
typedef jboolean (JNICALL *fn_verify)(void*, jclass, jstring);
typedef jboolean (JNICALL *fn_init)(void*, jclass, jstring, jint);
typedef jlong (JNICALL *fn_getpm)(void*, jobject);
typedef jobject (JNICALL *fn_createrc)(void*, jobject);
typedef jobject (JNICALL *fn_createfx)(void*, jobject, jstring, jobject, jboolean);
typedef jboolean (JNICALL *fn_rinit)(void*, jobject, jlong, jint);
typedef void (JNICALL *fn_setf)(void*, jobject, jlong, jstring, jdouble, jlong);
typedef void (JNICALL *fn_setb)(void*, jobject, jlong, jstring, jboolean, jlong);
typedef jobject (JNICALL *fn_renderbuf)(void*, jobject, jlong, jobjectArray, jbyteArray, jobject, jint, jint, jboolean, jlong, jint);

static fn_initjni g_initjni;
static fn_setam g_setam;
static fn_setint g_setint;
static fn_setbool g_setbool;
static fn_verify g_verify;
static fn_init g_init;
static fn_getpm g_getpm;
static fn_createrc g_createrc;
static fn_createfx g_createfx;
static fn_rinit g_rinit;
static fn_setf g_setf;
static fn_setb g_setb;
static fn_renderbuf g_renderbuf;

static jstring stack_str(const char *s) {
    static FObj slots[8];
    static int idx = 0;
    FObj *o = &slots[idx++ & 7];
    memset(o, 0, sizeof(*o));
    o->cls = class_for("java/lang/String");
    o->str = (char*)s;
    return (jstring)o;
}

static int write_full(int fd, const void *buf, size_t len) {
    const char *p = (const char*)buf;
    while (len > 0) {
        ssize_t n = write(fd, p, len);
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        p += n; len -= (size_t)n;
    }
    return 0;
}
static int read_full(int fd, void *buf, size_t len) {
    char *p = (char*)buf;
    while (len > 0) {
        ssize_t n = read(fd, p, len);
        if (n == 0) return len == 0 ? 0 : -1;
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        p += n; len -= (size_t)n;
    }
    return 0;
}

static void write_ready(int ok, const char *detail) {
    char buf[512];
    int n = snprintf(buf, sizeof(buf), "{\"ready\":%s,\"engine\":\"meishe-beauty\"%s%s%s}\n",
                     ok ? "true" : "false", detail ? ",\"error\":\"" : "",
                     detail ? detail : "", detail ? "\"" : "");
    write_full(g_proto_fd, buf, (size_t)n);
}

static void init_static_objects(void) {
    init_static_str(&g_str_empty, "");
    init_static_str(&g_str_pkg_name, "com.zui.camera");
    init_static_str(&g_str_cache_path, g_cache);
    init_static_str(&g_str_files_path, g_files);
    init_static_str(&g_str_manufacturer, "Lenovo");
    init_static_str(&g_str_model, "TB522FU");
    g_context.cls = class_for("android/content/Context");
    g_asset_manager.cls = class_for("android/content/res/AssetManager");
    g_pkg_mgr.cls = class_for("android/content/pm/PackageManager");
    g_pkg_info.cls = class_for("android/content/pm/PackageInfo");
    g_app_info.cls = class_for("android/content/pm/ApplicationInfo");
    g_prefs.cls = class_for("android/content/SharedPreferences");
    g_editor.cls = class_for("android/content/SharedPreferences$Editor");
    g_file_cache.cls = class_for("java/io/File");
    g_file_files.cls = class_for("java/io/File");
    g_looper.cls = class_for("android/os/Looper");
    g_sdk_obj.cls = class_for("com/meicam/effect/sdk/NvsEffectSdkContext");
    set_obj_field(&g_pkg_info, "packageName", (jobject)&g_str_pkg_name);
    set_obj_field(&g_pkg_info, "versionName", (jobject)&g_str_empty);
    set_obj_field(&g_pkg_info, "applicationInfo", (jobject)&g_app_info);
    set_int_field(&g_pkg_info, "versionCode", 1);
    set_obj_field(&g_app_info, "nativeLibraryDir", (jobject)&g_str_empty);
    set_obj_field(&g_app_info, "packageName", (jobject)&g_str_pkg_name);
    set_obj_field(&g_app_info, "dataDir", (jobject)&g_str_files_path);
    set_int_field(&g_app_info, "targetSdkVersion", 33);
    g_file_cache.str = g_cache;
    g_file_files.str = g_files;
    g_rational.cls = class_for("com/meicam/effect/sdk/NvsRational");
    set_int_field(&g_rational, "num", 9);
    set_int_field(&g_rational, "den", 16);
    g_frame_info.cls = class_for("com/meicam/effect/sdk/NvsVideoFrameInfo");
    g_bytes_obj.cls = class_for("[B");
    g_bytes_obj.kind = 1;
    g_effect_array.cls = class_for("com/meicam/effect/sdk/NvsEffect");
    g_effect_array.kind = 2;
    g_effect_array.len = 1;
    g_effect_array.objs = calloc(1, sizeof(FObj*));
    g_current_ctx = &g_context;
}

static int init_meishe(void) {
    const char *libdir = getenv("DUXCAMERA_STOCK_LIBS");
    char libpath[PATH_MAX];
    if (!libdir || !*libdir) libdir = "/home/kidult226/.local/share/dux-camera/stock/libs";
    snprintf(libpath, sizeof(libpath), "%s/libNvEffectSdkCore.so", libdir);
    g_lib_handle = dlopen(libpath, RTLD_NOW | RTLD_GLOBAL);
    if (!g_lib_handle) {
        LOG_ERR("[meishe] dlopen %s: %s\n", libpath, dlerror());
        return -1;
    }
    jint (*onload)(void*, void*) = dlsym(g_lib_handle, "JNI_OnLoad");
    if (!onload) return -1;
    jint rc = onload(&g_vm_cell, NULL);
    if (rc != JNI_VERSION_1_6) {
        LOG_ERR("[meishe] JNI_OnLoad returned 0x%x\n", rc);
        return -1;
    }
    g_initjni = (fn_initjni)find_native(g_ctx_cls, "nativeInitJNI");
    g_setam = (fn_setam)find_native(g_ctx_cls, "nativeSetAssetManager");
    g_setint = (fn_setint)find_native(g_ctx_cls, "nativeSetDebugLevel");
    g_setbool = (fn_setbool)find_native(g_ctx_cls, "nativeSetSaveDebugMessagesToFile");
    g_verify = (fn_verify)find_native(g_ctx_cls, "nativeVerifySdkLicenseFile");
    g_init = (fn_init)find_native(g_ctx_cls, "nativeInit");
    g_getpm = (fn_getpm)find_native(g_ctx_cls, "nativeGetAssetPackageManager");
    g_createrc = (fn_createrc)find_native(g_ctx_cls, "nativeCreateEffectRenderCore");
    g_createfx = (fn_createfx)find_native(g_ctx_cls, "nativeCreateVideoEffect");
    g_rinit = (fn_rinit)find_native("com/meicam/effect/sdk/NvsEffectRenderCore", "nativeInitialize");
    g_setf = (fn_setf)find_native("com/meicam/effect/sdk/NvsEffect", "nativeSetFloatVal");
    g_setb = (fn_setb)find_native("com/meicam/effect/sdk/NvsEffect", "nativeSetBooleanVal");
    g_renderbuf = (fn_renderbuf)find_native("com/meicam/effect/sdk/NvsEffectRenderCore", "nativeRenderEffectWithBuffer");
    if (!g_initjni || !g_setam || !g_verify || !g_init || !g_getpm || !g_createrc ||
        !g_createfx || !g_rinit || !g_setf || !g_setb || !g_renderbuf) {
        LOG_ERR("[meishe] missing native methods\n");
        return -1;
    }
    jclass ctxc = (jclass)class_for(g_ctx_cls);
    if (!g_initjni((void*)&g_env_cell, ctxc, (jobject)&g_context)) {
        LOG_ERR("[meishe] nativeInitJNI failed\n");
        return -1;
    }
    g_setam((void*)&g_env_cell, ctxc, (jobject)&g_asset_manager);
    if (g_setint) g_setint((void*)&g_env_cell, ctxc, 1);
    if (g_setbool) g_setbool((void*)&g_env_cell, ctxc, JNI_FALSE);
    if (!g_verify((void*)&g_env_cell, ctxc, stack_str("assets:/com_zui_camera.lic"))) {
        LOG_ERR("[meishe] license verification failed\n");
        return -1;
    }
    char init_env[PATH_MAX * 2 + 64];
    snprintf(init_env, sizeof(init_env), "HOME=%s\tTMPDIR=%s", g_home, g_home);
    if (!g_init((void*)&g_env_cell, ctxc, stack_str(init_env), 0)) {
        LOG_ERR("[meishe] nativeInit failed\n");
        return -1;
    }
    (void)g_getpm((void*)&g_env_cell, (jobject)&g_sdk_obj);
    g_rc_obj = (FObj*)g_createrc((void*)&g_env_cell, (jobject)&g_sdk_obj);
    if (!g_rc_obj) { LOG_ERR("[meishe] nativeCreateEffectRenderCore failed\n"); return -1; }
    g_rc_long = get_long_field(g_rc_obj, "m_internalObject");
    g_fx_obj = (FObj*)g_createfx((void*)&g_env_cell, (jobject)&g_sdk_obj,
                                 stack_str("Beauty"), (jobject)&g_rational, JNI_TRUE);
    if (!g_fx_obj) { LOG_ERR("[meishe] nativeCreateVideoEffect failed\n"); return -1; }
    g_fx_long = get_long_field(g_fx_obj, "m_internalObject");
    g_effect_array.objs[0] = g_fx_obj;
    if (!g_rc_long || !g_fx_long) { LOG_ERR("[meishe] invalid effect handles\n"); return -1; }
    g_setb((void*)&g_env_cell, (jobject)g_fx_obj, g_fx_long, stack_str("Default Beauty Enabled"), JNI_FALSE, -1);
    g_setb((void*)&g_env_cell, (jobject)g_fx_obj, g_fx_long, stack_str("Whitening Lut Enabled"), JNI_TRUE, -1);
    if (!g_rinit((void*)&g_env_cell, (jobject)g_rc_obj, g_rc_long, 6)) {
        LOG_ERR("[meishe] nativeInitialize failed\n");
        return -1;
    }
    g_render_ready = 1;
    return 0;
}

static int setup_home(void) {
    const char *given = getenv("DUXCAMERA_MEISHE_HOME");
    if (given && *given) {
        snprintf(g_home, sizeof(g_home), "%s", given);
        if (mkdir(g_home, 0700) != 0 && errno != EEXIST) return -1;
    } else {
        char tmpl[] = "/tmp/y900-meishe-camera-XXXXXX";
        if (!mkdtemp(tmpl)) return -1;
        snprintf(g_home, sizeof(g_home), "%s", tmpl);
    }
    snprintf(g_cache, sizeof(g_cache), "%s/cache", g_home);
    snprintf(g_files, sizeof(g_files), "%s/files", g_home);
    if (mkdir(g_cache, 0700) != 0 && errno != EEXIST) return -1;
    if (mkdir(g_files, 0700) != 0 && errno != EEXIST) return -1;
    return 0;
}

int main(void) {
    g_proto_fd = dup(1);
    if (g_proto_fd < 0) return 1;
    dup2(2, 1); /* keep library stdout off the binary protocol pipe */
    if (setup_home() != 0) {
        write_ready(0, "cannot create home directory");
        return 1;
    }
    init_jni();
    g_vmtbl[6] = (void*)vm_GetEnv;
    g_vm_cell = &g_vmtbl[0];
    init_static_objects();
    if (init_meishe() != 0) {
        write_ready(0, "Meishe init failed (check stock libs/assets/shims and license)");
        return 1;
    }
    write_ready(1, NULL);

    float last_smooth = -1.0f, last_whiten = -1.0f, last_rosy = -1.0f;
    unsigned char *inbuf = NULL;
    size_t in_alloc = 0;
    for (;;) {
        uint32_t hdr[13];
        ssize_t first = read(0, hdr, sizeof(hdr));
        if (first == 0) break;
        if (first < 0) { if (errno == EINTR) continue; break; }
        size_t got = (size_t)first;
        if (got != sizeof(hdr)) {
            if (read_full(0, (char*)hdr + got, sizeof(hdr) - got) != 0) break;
        }
        uint32_t magic = hdr[0], w = hdr[1], h = hdr[2], len = hdr[3];
        float smooth, whiten, rosy;
        memcpy(&smooth, &hdr[4], 4);
        memcpy(&whiten, &hdr[5], 4);
        memcpy(&rosy, &hdr[6], 4);
        if (magic != 0x4d534845u || w < 2 || h < 2 || (w & 1) || (h & 1) ||
            w > 8192 || h > 8192) {
            const char *msg = "invalid frame header";
            uint32_t rh[2] = {1, (uint32_t)strlen(msg)};
            write_full(g_proto_fd, rh, sizeof(rh));
            write_full(g_proto_fd, msg, strlen(msg));
            break;
        }
        size_t need = (size_t)w * (size_t)h * 3u / 2u;
        if (len != need) {
            const char *msg = "invalid frame length";
            uint32_t rh[2] = {1, (uint32_t)strlen(msg)};
            write_full(g_proto_fd, rh, sizeof(rh));
            write_full(g_proto_fd, msg, strlen(msg));
            break;
        }
        if (need > in_alloc) {
            unsigned char *p = realloc(inbuf, need);
            if (!p) { write_ready(0, "out of memory"); return 1; }
            inbuf = p; in_alloc = need;
        }
        if (read_full(0, inbuf, need) != 0) break;
        if (g_bytes_obj.data == NULL || g_bytes_obj.len != (jsize)need) {
            free(g_bytes_obj.data);
            g_bytes_obj.data = malloc(need);
            if (!g_bytes_obj.data) { write_ready(0, "out of memory"); return 1; }
            g_bytes_obj.len = (jsize)need;
        }
        memcpy(g_bytes_obj.data, inbuf, need);

        set_int_field(&g_frame_info, "frameWidth", (jint)w);
        set_int_field(&g_frame_info, "frameHeight", (jint)h);
        set_long_field(&g_frame_info, "frameTimestamp", 1);
        set_int_field(&g_frame_info, "pixelFormat", 0); /* NV21 */
        set_bool_field(&g_frame_info, "isRec601", 1);
        set_bool_field(&g_frame_info, "isFullRangeYuv", 0);
        set_int_field(&g_frame_info, "rowPitchY", (jint)w);
        set_int_field(&g_frame_info, "rowPitchUV", (jint)w);
        set_int_field(&g_frame_info, "displayRotation", 0);
        set_bool_field(&g_frame_info, "flipHorizontally", 0);

        if (smooth < 0) smooth = 0;
        if (whiten < 0) whiten = 0;
        if (rosy < 0) rosy = 0;
        if (smooth > 1) smooth = 1;
        if (whiten > 1) whiten = 1;
        if (rosy > 1) rosy = 1;
        if (smooth != last_smooth) {
            g_setf((void*)&g_env_cell, (jobject)g_fx_obj, g_fx_long,
                   stack_str("Strength"), (jdouble)smooth, -1);
            last_smooth = smooth;
        }
        if (whiten != last_whiten) {
            g_setf((void*)&g_env_cell, (jobject)g_fx_obj, g_fx_long,
                   stack_str("Whitening"), (jdouble)whiten, -1);
            last_whiten = whiten;
        }
        if (rosy != last_rosy) {
            g_setf((void*)&g_env_cell, (jobject)g_fx_obj, g_fx_long,
                   stack_str("Reddening"), (jdouble)rosy, -1);
            last_rosy = rosy;
        }

        FObj *out = (FObj*)g_renderbuf((void*)&g_env_cell, (jobject)g_rc_obj, g_rc_long,
                                       (jobjectArray)&g_effect_array, (jbyteArray)&g_bytes_obj,
                                       (jobject)&g_frame_info, 0, 0, JNI_TRUE, 1, 0);
        if (!out || out->kind != 4 || out->direct_cap < (long long)need || !out->direct_ptr) {
            const char *msg = "Meishe render failed";
            uint32_t rh[2] = {1, (uint32_t)strlen(msg)};
            write_full(g_proto_fd, rh, sizeof(rh));
            write_full(g_proto_fd, msg, strlen(msg));
            if (!g_fail_logged) { g_fail_logged = 1; LOG_ERR("[meishe] %s\n", msg); }
            continue;
        }
        uint32_t rh[2] = {0, (uint32_t)need};
        if (write_full(g_proto_fd, rh, sizeof(rh)) != 0) break;
        if (write_full(g_proto_fd, out->direct_ptr, need) != 0) break;
    }
    _exit(0);
}
