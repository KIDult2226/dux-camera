/*
 * Probe whether the Android arm64 closed-source camera libraries can be loaded
 * directly on glibc Linux (Y900 / ARM64) with a small compatibility shim.
 *
 * Usage: probe <stock-libs-dir>
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static void *load_one(const char *dir, const char *name) {
    char path[1024];
    snprintf(path, sizeof(path), "%s/%s", dir, name);
    void *handle = dlopen(path, RTLD_NOW | RTLD_GLOBAL);
    if (!handle) {
        printf("LOAD FAIL %-28s %s\n", name, dlerror());
        return NULL;
    }
    printf("LOAD OK   %-28s\n", name);
    return handle;
}

static void probe_symbol(void *handle, const char *name, int call_getter) {
    if (!handle)
        return;
    void *sym = dlsym(handle, name);
    printf("  %-36s %s\n", name, sym ? "present" : "MISSING");
    if (sym && call_getter) {
        const char *(*getter)(void) = (const char *(*)(void))sym;
        const char *value = getter();
        printf("    -> %s\n", value ? value : "(null)");
    }
}

int main(int argc, char **argv) {
    if (argc < 2) {
        fprintf(stderr, "usage: %s <stock-libs-dir>\n", argv[0]);
        return 2;
    }
    const char *dir = argv[1];
    setvbuf(stdout, NULL, _IONBF, 0);

    void *arc = load_one(dir, "libarcsoft_hdr_detection.so");
    probe_symbol(arc, "ARC_HDRD_GetVersion", 0);
    probe_symbol(arc, "ARC_HDRD_Init", 0);
    probe_symbol(arc, "ARC_HDRD_Process", 0);
    probe_symbol(arc, "ARC_HDRD_Uninit", 0);
    if (arc) {
        const char *(*version)(void) =
            (const char *(*)(void))dlsym(arc, "ARC_HDRD_GetVersion");
        if (version)
            printf("    ARC_HDRD version: %s\n", version());
    }

    void *bokeh = load_one(dir, "libbst_singlebokeh.so");
    probe_symbol(bokeh, "Java_com_zui_camera_lcaf_bokeh_BstSingleBokehJNI_do_1init", 0);
    probe_symbol(bokeh, "Java_com_zui_camera_lcaf_bokeh_BstSingleBokehJNI_do_1process", 0);
    probe_symbol(bokeh, "_ZN4lcaf18BstSingleBokehCore4initEiPKcS2_hi", 0);
    probe_symbol(bokeh, "_ZN4lcaf18BstSingleBokehCore7processENS_16YUVFrameMetadataEhiiiiii", 0);
    probe_symbol(bokeh, "BSTAIBokehInit", 0);
    probe_symbol(bokeh, "BSTAIBokehRender", 0);

    void *scene = load_one(dir, "libbst_ai_scene_jni.so");
    probe_symbol(scene, "Java_com_zui_camera_lcaf_aiscene_BstAiSceneJNI_doInit", 0);
    probe_symbol(scene, "BSTAISceneInit", 0);
    probe_symbol(scene, "BSTAISceneRender", 0);

    void *filter = load_one(dir, "libjniBstFilter.so");
    probe_symbol(filter, "Java_com_bst_BstFilterJniProxy_nativeBstFilterInit", 0);
    probe_symbol(filter, "Java_com_bst_BstFilterJniProxy_nativeBstFilterProcess", 0);
    probe_symbol(filter, "bstFilterInit", 0);
    probe_symbol(filter, "bstProcessFilter", 0);

    void *dslr = load_one(dir, "libBSTDSLR.so");
    probe_symbol(dslr, "BSTAISceneInit", 0);
    probe_symbol(dslr, "BSTAISceneRender", 0);
    probe_symbol(dslr, "BSTDSLRGetVersion", 0);

    void *meishe = load_one(dir, "libNvEffectSdkCore.so");
    probe_symbol(meishe, "JNI_OnLoad", 0);
    fflush(NULL);
    _exit(0);
}
