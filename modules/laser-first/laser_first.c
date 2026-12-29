/*
 * cornice-laser-first: Live OpenVR IVRSettings helper for Laser First.
 *
 * Connects to a running SteamVR vrserver as VRApplication_Background (never
 * auto-launches vrserver) via dlopen() of libopenvr_api.so and reads or updates
 * dashboard.preferGamepadMode immediately without restarting SteamVR.
 *
 * Usage:
 *   cornice-laser-first get
 *   cornice-laser-first set <false|true|remove>
 *
 * Exit codes:
 *   0  Success (stdout: "preferGamepadMode=true|false\n")
 *   1  Usage or OpenVR settings error
 *   2  SteamVR vrserver is not running / OpenVR library unavailable
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define VR_APPLICATION_BACKGROUND 3
#define VR_INIT_ERROR_NONE 0
#define VR_SETTINGS_ERROR_NONE 0
#define VR_SETTINGS_ERROR_UNSET_NO_DEFAULT 5
#define IVRSETTINGS_FNTABLE_VERSION "FnTable:IVRSettings_003"
#define MAX_VRPATH_BYTES (64 * 1024)

struct VR_IVRSettings_FnTable {
    char *(*GetSettingsErrorNameFromEnum)(int eError);
    void (*SetBool)(char *pchSection, char *pchSettingsKey, bool bValue, int *peError);
    void (*SetInt32)(char *pchSection, char *pchSettingsKey, int32_t nValue, int *peError);
    void (*SetFloat)(char *pchSection, char *pchSettingsKey, float flValue, int *peError);
    void (*SetString)(char *pchSection, char *pchSettingsKey, char *pchValue, int *peError);
    bool (*GetBool)(char *pchSection, char *pchSettingsKey, int *peError);
    int32_t (*GetInt32)(char *pchSection, char *pchSettingsKey, int *peError);
    float (*GetFloat)(char *pchSection, char *pchSettingsKey, int *peError);
    void (*GetString)(char *pchSection, char *pchSettingsKey, char *pchValue, uint32_t unValueLen, int *peError);
    void (*RemoveSection)(char *pchSection, int *peError);
    void (*RemoveKeyInSection)(char *pchSection, char *pchSettingsKey, int *peError);
};

typedef intptr_t (*vr_init_internal_fn)(int *peError, int eType);
typedef void (*vr_shutdown_internal_fn)(void);
typedef intptr_t (*vr_get_generic_interface_fn)(const char *pchInterfaceVersion, int *peError);

static const char *const kArchSubdirs[] = {
#if defined(__aarch64__)
    "bin/linuxarm64/libopenvr_api.so",
    "bin/linux64/libopenvr_api.so",
#else
    "bin/linux64/libopenvr_api.so",
    "bin/linuxarm64/libopenvr_api.so",
#endif
};

static void *dlopen_openvr_path(const char *path) {
    /*
     * RTLD_NODELETE avoids unloading libopenvr_api.so / vrclient.so C++ static
     * destructors during process teardown of this one-shot CLI helper.
     */
    return dlopen(path, RTLD_NOW | RTLD_LOCAL | RTLD_NODELETE);
}

static void *try_runtime_dir(const char *runtime_dir) {
    if (!runtime_dir || runtime_dir[0] == '\0') return NULL;
    char candidate[1280];
    for (size_t i = 0; i < sizeof(kArchSubdirs) / sizeof(kArchSubdirs[0]); i++) {
        int n = snprintf(candidate, sizeof(candidate), "%s/%s", runtime_dir, kArchSubdirs[i]);
        if (n <= 0 || (size_t)n >= sizeof(candidate)) continue;
        if (access(candidate, R_OK) == 0) {
            void *h = dlopen_openvr_path(candidate);
            if (h) return h;
        }
    }
    return NULL;
}

static const char *skip_ws(const char *p) {
    while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n') p++;
    return p;
}

/* Decode a JSON string literal starting at *pp == '"', advancing *pp past '"'. */
static bool parse_json_string(const char **pp, char *out, size_t out_cap) {
    const char *p = *pp;
    if (*p != '"') return false;
    p++;
    size_t w = 0;
    while (*p && *p != '"') {
        char ch = *p++;
        if (ch == '\\') {
            if (*p == '\0') return false;
            ch = *p++;
            if (ch == 'n') ch = '\n';
            else if (ch == 'r') ch = '\r';
            else if (ch == 't') ch = '\t';
        }
        if (out && out_cap > 0) {
            if (w + 1 >= out_cap) return false;
            out[w++] = ch;
        }
    }
    if (*p != '"') return false;
    if (out && out_cap > 0) out[w] = '\0';
    *pp = p + 1;
    return true;
}

/* Skip any JSON value starting at *pp (bounded depth). */
static bool skip_json_value(const char **pp, int depth) {
    if (depth > 32) return false;
    const char *p = skip_ws(*pp);
    if (*p == '"') {
        *pp = p;
        return parse_json_string(pp, NULL, 0);
    }
    if (*p == '{' || *p == '[') {
        char close_ch = (*p == '{') ? '}' : ']';
        p = skip_ws(p + 1);
        if (*p == close_ch) {
            *pp = p + 1;
            return true;
        }
        for (;;) {
            if (close_ch == '}') {
                if (!parse_json_string(&p, NULL, 0)) return false;
                p = skip_ws(p);
                if (*p != ':') return false;
                p++;
            }
            if (!skip_json_value(&p, depth + 1)) return false;
            p = skip_ws(p);
            if (*p == ',') {
                p = skip_ws(p + 1);
                continue;
            }
            if (*p == close_ch) {
                *pp = p + 1;
                return true;
            }
            return false;
        }
    }
    const char *start = p;
    while (*p && *p != ',' && *p != '}' && *p != ']' &&
           *p != ' ' && *p != '\t' && *p != '\r' && *p != '\n') {
        p++;
    }
    if (p == start) return false;
    *pp = p;
    return true;
}

static void *open_from_vrpath(const char *vrpath_file) {
    FILE *fp = fopen(vrpath_file, "rb");
    if (!fp) return NULL;
    char *buf = malloc(MAX_VRPATH_BYTES + 1);
    if (!buf) {
        fclose(fp);
        return NULL;
    }
    size_t n = fread(buf, 1, MAX_VRPATH_BYTES, fp);
    fclose(fp);
    buf[n] = '\0';

    const char *p = buf;
    if (n >= 3 && (unsigned char)p[0] == 0xEF && (unsigned char)p[1] == 0xBB && (unsigned char)p[2] == 0xBF) {
        p += 3;
    }
    p = skip_ws(p);
    if (*p != '{') {
        free(buf);
        return NULL;
    }
    p = skip_ws(p + 1);

    void *found = NULL;
    while (*p && *p != '}') {
        char key[128];
        if (!parse_json_string(&p, key, sizeof(key))) break;
        p = skip_ws(p);
        if (*p != ':') break;
        p = skip_ws(p + 1);

        if (strcmp(key, "runtime") == 0 && *p == '[') {
            p = skip_ws(p + 1);
            while (*p && *p != ']') {
                char dir[1024];
                if (*p == '"' && parse_json_string(&p, dir, sizeof(dir))) {
                    found = try_runtime_dir(dir);
                    if (found) break;
                } else if (!skip_json_value(&p, 1)) {
                    break;
                }
                p = skip_ws(p);
                if (*p == ',') {
                    p = skip_ws(p + 1);
                } else {
                    break;
                }
            }
            if (found) break;
            if (*p == ']') p++;
        } else {
            if (!skip_json_value(&p, 1)) break;
        }
        p = skip_ws(p);
        if (*p == ',') {
            p = skip_ws(p + 1);
        } else {
            break;
        }
    }

    free(buf);
    return found;
}

static void *open_openvr_lib(void) {
    const char *override = getenv("CORNICE_OPENVR_LIB");
    if (override && override[0] != '\0') {
        return dlopen_openvr_path(override);
    }

    char vrpath[1024];
    vrpath[0] = '\0';
    const char *xdg = getenv("XDG_CONFIG_HOME");
    const char *home = getenv("HOME");
    if (xdg && xdg[0] != '\0') {
        int n = snprintf(vrpath, sizeof(vrpath), "%s/openvr/openvrpaths.vrpath", xdg);
        if (n <= 0 || (size_t)n >= sizeof(vrpath)) vrpath[0] = '\0';
    } else if (home && home[0] != '\0') {
        int n = snprintf(vrpath, sizeof(vrpath), "%s/.config/openvr/openvrpaths.vrpath", home);
        if (n <= 0 || (size_t)n >= sizeof(vrpath)) vrpath[0] = '\0';
    }

    if (vrpath[0] != '\0') {
        void *h = open_from_vrpath(vrpath);
        if (h) return h;
    }

    return try_runtime_dir("/opt/steamvr");
}

int main(int argc, char **argv) {
    enum { OP_GET, OP_SET_FALSE, OP_SET_TRUE, OP_REMOVE } op;

    if (argc == 2 && strcmp(argv[1], "get") == 0) {
        op = OP_GET;
    } else if (argc == 3 && strcmp(argv[1], "set") == 0) {
        if (strcmp(argv[2], "false") == 0) {
            op = OP_SET_FALSE;
        } else if (strcmp(argv[2], "true") == 0) {
            op = OP_SET_TRUE;
        } else if (strcmp(argv[2], "remove") == 0) {
            op = OP_REMOVE;
        } else {
            fprintf(stderr, "Usage: %s <get|set <false|true|remove>>\n", argv[0]);
            return 1;
        }
    } else {
        fprintf(stderr, "Usage: %s <get|set <false|true|remove>>\n", argv[0]);
        return 1;
    }

    void *lib = open_openvr_lib();
    if (!lib) {
        fprintf(stderr, "OpenVR library not available\n");
        return 2;
    }

    vr_init_internal_fn vr_init = NULL;
    vr_shutdown_internal_fn vr_shutdown = NULL;
    vr_get_generic_interface_fn vr_get_iface = NULL;
    *(void **)(&vr_init) = dlsym(lib, "VR_InitInternal");
    *(void **)(&vr_shutdown) = dlsym(lib, "VR_ShutdownInternal");
    *(void **)(&vr_get_iface) = dlsym(lib, "VR_GetGenericInterface");
    if (!vr_init || !vr_shutdown || !vr_get_iface) {
        fprintf(stderr, "OpenVR library missing expected entry points\n");
        return 2;
    }

    int init_err = VR_INIT_ERROR_NONE;
    vr_init(&init_err, VR_APPLICATION_BACKGROUND);
    if (init_err != VR_INIT_ERROR_NONE) {
        fprintf(stderr, "VR_InitInternal(Background) returned %d\n", init_err);
        return 2;
    }

    int iface_err = VR_INIT_ERROR_NONE;
    struct VR_IVRSettings_FnTable *st =
        (struct VR_IVRSettings_FnTable *)vr_get_iface(IVRSETTINGS_FNTABLE_VERSION, &iface_err);
    if (!st || iface_err != VR_INIT_ERROR_NONE || !st->GetBool || !st->SetBool || !st->RemoveKeyInSection) {
        fprintf(stderr, "IVRSettings_003 unavailable (err=%d)\n", iface_err);
        vr_shutdown();
        return 1;
    }

    char sec[] = "dashboard";
    char key[] = "preferGamepadMode";
    int serr = VR_SETTINGS_ERROR_NONE;

    if (op == OP_SET_FALSE) {
        st->SetBool(sec, key, false, &serr);
    } else if (op == OP_SET_TRUE) {
        st->SetBool(sec, key, true, &serr);
    } else if (op == OP_REMOVE) {
        st->RemoveKeyInSection(sec, key, &serr);
    }

    if (serr != VR_SETTINGS_ERROR_NONE) {
        const char *name = st->GetSettingsErrorNameFromEnum ? st->GetSettingsErrorNameFromEnum(serr) : "unknown";
        fprintf(stderr, "OpenVR settings write failed: %d (%s)\n", serr, name ? name : "unknown");
        vr_shutdown();
        return 1;
    }

    serr = VR_SETTINGS_ERROR_NONE;
    bool cur = st->GetBool(sec, key, &serr);
    if (serr == VR_SETTINGS_ERROR_UNSET_NO_DEFAULT && (op == OP_REMOVE || op == OP_GET)) {
        cur = true;
        serr = VR_SETTINGS_ERROR_NONE;
    }
    if (serr != VR_SETTINGS_ERROR_NONE) {
        const char *name = st->GetSettingsErrorNameFromEnum ? st->GetSettingsErrorNameFromEnum(serr) : "unknown";
        fprintf(stderr, "OpenVR settings read failed: %d (%s)\n", serr, name ? name : "unknown");
        vr_shutdown();
        return 1;
    }

    printf("preferGamepadMode=%s\n", cur ? "true" : "false");
    fflush(stdout);
    vr_shutdown();
    return 0;
}
