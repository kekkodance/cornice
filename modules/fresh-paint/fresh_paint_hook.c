/*
 * libcornice_fresh_paint.so - SteamOS-matched visual overhaul hook for
 * SteamVR's in-headset VR Settings overlay served by vrserver.
 *
 * Activates only inside vrserver and only for paths ending in:
 *  - /dashboard/css/systemui.css
 *  - /dashboard/systemui.js
 *
 * Appends the embedded SteamOS theme CSS and additive DOM attribute tagger
 * via SYS_memfd_create and adjusts st_size/st_mtime so vrserver's
 * Content-Length and Etag stay exact and cache-coherent across updates.
 */

#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <unistd.h>

#include <embedded_assets.h>
#include "fresh_paint_logic.h"

#ifndef _STAT_VER
#define _STAT_VER 0
#endif

typedef int (*xstat_fn_t)(int, const char *, struct stat *);
typedef int (*xstat64_fn_t)(int, const char *, struct stat64 *);
typedef int (*stat_fn_t)(const char *, struct stat *);
typedef int (*stat64_fn_t)(const char *, struct stat64 *);
typedef FILE *(*fopen_fn_t)(const char *, const char *);

static pthread_once_t g_init_once = PTHREAD_ONCE_INIT;
static pthread_mutex_t g_state_lock = PTHREAD_MUTEX_INITIALIZER;
static _Atomic bool g_is_vrserver = false;
static char g_css_override[PATH_MAX];
static char g_js_override[PATH_MAX];
static char g_state_dir[PATH_MAX];
static char g_state_path[PATH_MAX];
static _Atomic uint64_t g_css_served = 0;
static _Atomic uint64_t g_js_served = 0;

static xstat_fn_t g_real_xstat = NULL;
static xstat64_fn_t g_real_xstat64 = NULL;
static stat_fn_t g_real_stat = NULL;
static stat64_fn_t g_real_stat64 = NULL;
static fopen_fn_t g_real_fopen = NULL;
static fopen_fn_t g_real_fopen64 = NULL;

static void *resolve_sym(const char *name, const char *ver) {
    void *p = NULL;
    if (ver) {
        p = dlvsym(RTLD_NEXT, name, ver);
    }
    if (!p) {
        p = dlsym(RTLD_NEXT, name);
    }
    return p;
}

static bool write_all(int fd, const void *buf, size_t len) {
    const uint8_t *p = (const uint8_t *)buf;
    while (len > 0) {
        ssize_t w = write(fd, p, len);
        if (w < 0) {
            if (errno == EINTR) {
                continue;
            }
            return false;
        }
        if (w == 0) {
            return false;
        }
        p += (size_t)w;
        len -= (size_t)w;
    }
    return true;
}

static bool path_basename_eq(const char *path, const char *target) {
    if (!path || !target) {
        return false;
    }
    const char *slash = strrchr(path, '/');
    const char *base = slash ? slash + 1 : path;
    return strcmp(base, target) == 0;
}

static bool detect_is_vrserver(void) {
    char exe[PATH_MAX];
    ssize_t n = readlink("/proc/self/exe", exe, sizeof(exe) - 1);
    if (n > 0) {
        exe[n] = '\0';
        if (path_basename_eq(exe, "vrserver")) {
            return true;
        }
    }
    char comm[64] = {0};
    int fd = open("/proc/self/comm", O_RDONLY | O_CLOEXEC);
    if (fd >= 0) {
        ssize_t cn = read(fd, comm, sizeof(comm) - 1);
        close(fd);
        if (cn > 0) {
            while (cn > 0 && (comm[cn - 1] == '\n' || comm[cn - 1] == '\r')) {
                comm[--cn] = '\0';
            }
            if (strcmp(comm, "vrserver") == 0) {
                return true;
            }
        }
    }
    return false;
}

static void strip_self_from_ld_preload(void) {
    const char *ldp = getenv("LD_PRELOAD");
    if (!ldp || !ldp[0]) {
        return;
    }

    Dl_info self_info;
    const char *self_path = NULL;
    size_t self_path_len = 0;
    if (dladdr(&g_is_vrserver, &self_info) && self_info.dli_fname && self_info.dli_fname[0]) {
        self_path = self_info.dli_fname;
        self_path_len = strlen(self_path);
    }

    static const char kSelfBase[] = "libcornice_fresh_paint.so";
    const size_t kSelfBaseLen = sizeof(kSelfBase) - 1;

    char out[4096];
    size_t out_len = 0;
    bool removed = false;
    const char *p = ldp;

    while (*p) {
        while (*p == ':' || *p == ' ' || *p == '\t') {
            p++;
        }
        if (!*p) {
            break;
        }
        const char *tok = p;
        while (*p && *p != ':' && *p != ' ' && *p != '\t') {
            p++;
        }
        size_t len = (size_t)(p - tok);

        const char *base = tok;
        size_t base_len = len;
        for (size_t j = 0; j < len; j++) {
            if (tok[j] == '/') {
                base = tok + j + 1;
                base_len = len - j - 1;
            }
        }

        bool is_self = (base_len == kSelfBaseLen && memcmp(base, kSelfBase, kSelfBaseLen) == 0);
        if (!is_self && self_path && len == self_path_len && memcmp(tok, self_path, len) == 0) {
            is_self = true;
        }
        if (is_self) {
            removed = true;
            continue;
        }

        size_t need = len + (out_len > 0 ? 1u : 0u);
        if (out_len + need >= sizeof(out)) {
            return;
        }
        if (out_len > 0) {
            out[out_len++] = ':';
        }
        memcpy(out + out_len, tok, len);
        out_len += len;
    }

    if (!removed) {
        return;
    }
    if (out_len == 0) {
        unsetenv("LD_PRELOAD");
    } else {
        out[out_len] = '\0';
        setenv("LD_PRELOAD", out, 1);
    }
}

static void write_runtime_state(void) {
    if (!atomic_load_explicit(&g_is_vrserver, memory_order_acquire) ||
        g_state_dir[0] == '\0' || g_state_path[0] == '\0') {
        return;
    }
    int saved_errno = errno;
    pthread_mutex_lock(&g_state_lock);

    (void)mkdir(g_state_dir, 0700);
    char tmp_path[PATH_MAX];
    int n = snprintf(tmp_path, sizeof(tmp_path), "%s.tmp.%ld",
                     g_state_path, (long)getpid());
    if (n > 0 && (size_t)n < sizeof(tmp_path)) {
        (void)unlink(tmp_path);
        int fd = open(tmp_path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0600);
        if (fd >= 0) {
            char body[160];
            uint64_t css_n = atomic_load_explicit(&g_css_served, memory_order_relaxed);
            uint64_t js_n = atomic_load_explicit(&g_js_served, memory_order_relaxed);
            int blen = snprintf(body, sizeof(body),
                                "pid=%ld\ncss_served=%llu\njs_served=%llu\n",
                                (long)getpid(),
                                (unsigned long long)css_n,
                                (unsigned long long)js_n);
            bool ok = blen > 0 && (size_t)blen < sizeof(body) &&
                      write_all(fd, body, (size_t)blen);
            close(fd);
            if (ok) {
                if (rename(tmp_path, g_state_path) != 0) {
                    (void)unlink(tmp_path);
                }
            } else {
                (void)unlink(tmp_path);
            }
        }
    }

    pthread_mutex_unlock(&g_state_lock);
    errno = saved_errno;
}

static void copy_env_abs_path(const char *env_name, char *dst, size_t dst_cap) {
    dst[0] = '\0';
    const char *val = getenv(env_name);
    if (!val || val[0] != '/') {
        return;
    }
    int n = snprintf(dst, dst_cap, "%s", val);
    if (n <= 0 || (size_t)n >= dst_cap) {
        dst[0] = '\0';
    }
}

static void init_hook(void) {
    int saved_errno = errno;
    g_real_xstat = (xstat_fn_t)resolve_sym("__xstat", "GLIBC_2.17");
    g_real_xstat64 = (xstat64_fn_t)resolve_sym("__xstat64", "GLIBC_2.17");
    g_real_stat = (stat_fn_t)resolve_sym("stat", NULL);
    g_real_stat64 = (stat64_fn_t)resolve_sym("stat64", NULL);
    g_real_fopen = (fopen_fn_t)resolve_sym("fopen", "GLIBC_2.17");
    g_real_fopen64 = (fopen_fn_t)resolve_sym("fopen64", "GLIBC_2.17");

    bool is_vr = detect_is_vrserver();
    if (is_vr) {
        copy_env_abs_path("CORNICE_FRESH_PAINT_CSS", g_css_override, sizeof(g_css_override));
        copy_env_abs_path("CORNICE_FRESH_PAINT_JS", g_js_override, sizeof(g_js_override));

        const char *rt = getenv("XDG_RUNTIME_DIR");
        if (rt && rt[0] == '/') {
            int dn = snprintf(g_state_dir, sizeof(g_state_dir), "%s/cornice-fresh-paint", rt);
            int pn = snprintf(g_state_path, sizeof(g_state_path), "%s/cornice-fresh-paint/state", rt);
            if (dn <= 0 || (size_t)dn >= sizeof(g_state_dir) ||
                pn <= 0 || (size_t)pn >= sizeof(g_state_path)) {
                g_state_dir[0] = '\0';
                g_state_path[0] = '\0';
            }
        }
        strip_self_from_ld_preload();
        atomic_store_explicit(&g_is_vrserver, true, memory_order_release);
        write_runtime_state();
    }
    errno = saved_errno;
}

__attribute__((constructor))
static void fresh_paint_ctor(void) {
    pthread_once(&g_init_once, init_hook);
}

static const char *override_path_for(fresh_paint_kind_t kind) {
    if (kind == FRESH_PAINT_KIND_CSS && g_css_override[0] != '\0') {
        return g_css_override;
    }
    if (kind == FRESH_PAINT_KIND_JS && g_js_override[0] != '\0') {
        return g_js_override;
    }
    return NULL;
}

static int raw_stat_file(const char *path, struct stat *st) {
    if (g_real_stat) {
        return g_real_stat(path, st);
    }
    if (g_real_xstat) {
        return g_real_xstat(_STAT_VER, path, st);
    }
    errno = ENOSYS;
    return -1;
}

static bool copy_stream_to_fd(FILE *src, int dst_fd, size_t max_bytes, size_t *written_out) {
    uint8_t buf[16384];
    size_t total = 0;
    for (;;) {
        size_t n = fread(buf, 1, sizeof(buf), src);
        if (n > 0) {
            if (total + n > max_bytes) {
                return false;
            }
            if (!write_all(dst_fd, buf, n)) {
                return false;
            }
            total += n;
        }
        if (n < sizeof(buf)) {
            if (ferror(src)) {
                return false;
            }
            break;
        }
    }
    if (written_out) {
        *written_out = total;
    }
    return true;
}

static bool resolve_payload_meta(fresh_paint_kind_t kind, size_t *len_out, uint32_t *tag_out) {
    int saved_errno = errno;
    const char *override = override_path_for(kind);
    if (override && access(override, R_OK) == 0) {
        struct stat est;
        if (raw_stat_file(override, &est) == 0 && S_ISREG(est.st_mode) &&
            est.st_size > 0 && (size_t)est.st_size <= FRESH_PAINT_MAX_APPEND_BYTES) {
            *len_out = (size_t)est.st_size;
            *tag_out = (uint32_t)est.st_mtim.tv_sec;
            errno = saved_errno;
            return true;
        }
    }
    errno = saved_errno;
    if (kind == FRESH_PAINT_KIND_CSS) {
        *len_out = k_fresh_paint_css_len;
        *tag_out = k_fresh_paint_css_tag;
        return true;
    }
    if (kind == FRESH_PAINT_KIND_JS) {
        *len_out = k_fresh_paint_js_len;
        *tag_out = k_fresh_paint_js_tag;
        return true;
    }
    return false;
}

static FILE *open_combined_file(const char *orig_path, fresh_paint_kind_t kind) {
    if (!g_real_fopen) {
        return NULL;
    }

    int saved_errno = errno;
    FILE *orig_fp = g_real_fopen(orig_path, "rb");
    if (!orig_fp) {
        return NULL;
    }

    struct stat orig_st;
    if (fstat(fileno(orig_fp), &orig_st) != 0 || !S_ISREG(orig_st.st_mode) ||
        orig_st.st_size < 0 || (uint64_t)orig_st.st_size > FRESH_PAINT_MAX_ORIG_BYTES) {
        fclose(orig_fp);
        errno = saved_errno;
        return NULL;
    }

    const char *override = override_path_for(kind);
    FILE *extra_fp = NULL;
    if (override) {
        FILE *cand = g_real_fopen(override, "rb");
        if (cand) {
            struct stat est;
            if (fstat(fileno(cand), &est) == 0 && S_ISREG(est.st_mode) &&
                est.st_size > 0 && (size_t)est.st_size <= FRESH_PAINT_MAX_APPEND_BYTES) {
                extra_fp = cand;
            } else {
                fclose(cand);
            }
        }
    }

    const uint8_t *embedded_buf = (kind == FRESH_PAINT_KIND_CSS) ? k_fresh_paint_css : k_fresh_paint_js;
    size_t embedded_len = (kind == FRESH_PAINT_KIND_CSS) ? k_fresh_paint_css_len : k_fresh_paint_js_len;

    int fd = (int)syscall(SYS_memfd_create, "cornice_fresh_paint", (unsigned int)MFD_CLOEXEC);
    if (fd < 0) {
        if (extra_fp) {
            fclose(extra_fp);
        }
        fclose(orig_fp);
        errno = saved_errno;
        return NULL;
    }

    size_t orig_len = 0;
    size_t extra_len = 0;
    bool ok = copy_stream_to_fd(orig_fp, fd, FRESH_PAINT_MAX_ORIG_BYTES, &orig_len) &&
              write_all(fd, "\n", 1);
    if (ok) {
        if (extra_fp) {
            ok = copy_stream_to_fd(extra_fp, fd, FRESH_PAINT_MAX_APPEND_BYTES, &extra_len) &&
                 extra_len > 0;
            if (!ok) {
                /* Fall back to embedded payload if override failed mid-read. */
                if (ftruncate(fd, (off_t)(orig_len + 1u)) == 0 &&
                    lseek(fd, (off_t)(orig_len + 1u), SEEK_SET) == (off_t)(orig_len + 1u)) {
                    ok = embedded_len > 0 && write_all(fd, embedded_buf, embedded_len);
                }
            }
        } else {
            ok = embedded_len > 0 && write_all(fd, embedded_buf, embedded_len);
        }
    }
    if (ok) {
        ok = (lseek(fd, 0, SEEK_SET) == 0);
    }

    fclose(orig_fp);
    if (extra_fp) {
        fclose(extra_fp);
    }

    if (!ok) {
        close(fd);
        errno = saved_errno;
        return NULL;
    }

    FILE *mem_fp = fdopen(fd, "rb");
    if (!mem_fp) {
        close(fd);
        errno = saved_errno;
        return NULL;
    }

    if (kind == FRESH_PAINT_KIND_CSS) {
        atomic_fetch_add_explicit(&g_css_served, 1, memory_order_relaxed);
    } else if (kind == FRESH_PAINT_KIND_JS) {
        atomic_fetch_add_explicit(&g_js_served, 1, memory_order_relaxed);
    }
    write_runtime_state();
    errno = saved_errno;
    return mem_fp;
}

static void maybe_patch_stat(const char *path, mode_t mode, off_t *st_size, time_t *st_mtime_sec) {
    if (!S_ISREG(mode)) {
        return;
    }
    fresh_paint_kind_t kind = fresh_paint_match_kind(path);
    if (kind == FRESH_PAINT_KIND_NONE) {
        return;
    }
    size_t extra_len = 0;
    uint32_t extra_tag = 0;
    if (resolve_payload_meta(kind, &extra_len, &extra_tag)) {
        (void)fresh_paint_patch_stat_values(st_size, st_mtime_sec, extra_len, extra_tag);
    }
}

__attribute__((visibility("default")))
int __xstat(int ver, const char *path, struct stat *st) {
    pthread_once(&g_init_once, init_hook);
    if (!g_real_xstat) {
        errno = ENOSYS;
        return -1;
    }
    int rc = g_real_xstat(ver, path, st);
    if (rc == 0 && atomic_load_explicit(&g_is_vrserver, memory_order_acquire)) {
        maybe_patch_stat(path, st->st_mode, &st->st_size, &st->st_mtim.tv_sec);
    }
    return rc;
}

__attribute__((visibility("default")))
int __xstat64(int ver, const char *path, struct stat64 *st) {
    pthread_once(&g_init_once, init_hook);
    if (!g_real_xstat64) {
        errno = ENOSYS;
        return -1;
    }
    int rc = g_real_xstat64(ver, path, st);
    if (rc == 0 && atomic_load_explicit(&g_is_vrserver, memory_order_acquire)) {
        off_t sz = (off_t)st->st_size;
        time_t mt = st->st_mtim.tv_sec;
        maybe_patch_stat(path, st->st_mode, &sz, &mt);
        st->st_size = (off64_t)sz;
        st->st_mtim.tv_sec = mt;
    }
    return rc;
}

__attribute__((visibility("default")))
int stat(const char *path, struct stat *st) {
    pthread_once(&g_init_once, init_hook);
    if (!g_real_stat) {
        if (g_real_xstat) {
            return __xstat(_STAT_VER, path, st);
        }
        errno = ENOSYS;
        return -1;
    }
    int rc = g_real_stat(path, st);
    if (rc == 0 && atomic_load_explicit(&g_is_vrserver, memory_order_acquire)) {
        maybe_patch_stat(path, st->st_mode, &st->st_size, &st->st_mtim.tv_sec);
    }
    return rc;
}

__attribute__((visibility("default")))
int stat64(const char *path, struct stat64 *st) {
    pthread_once(&g_init_once, init_hook);
    if (!g_real_stat64) {
        if (g_real_xstat64) {
            return __xstat64(_STAT_VER, path, st);
        }
        errno = ENOSYS;
        return -1;
    }
    int rc = g_real_stat64(path, st);
    if (rc == 0 && atomic_load_explicit(&g_is_vrserver, memory_order_acquire)) {
        off_t sz = (off_t)st->st_size;
        time_t mt = st->st_mtim.tv_sec;
        maybe_patch_stat(path, st->st_mode, &sz, &mt);
        st->st_size = (off64_t)sz;
        st->st_mtim.tv_sec = mt;
    }
    return rc;
}

__attribute__((visibility("default")))
FILE *fopen(const char *path, const char *mode) {
    pthread_once(&g_init_once, init_hook);
    if (!g_real_fopen) {
        errno = ENOSYS;
        return NULL;
    }
    if (atomic_load_explicit(&g_is_vrserver, memory_order_acquire) &&
        fresh_paint_is_readonly_mode(mode)) {
        fresh_paint_kind_t kind = fresh_paint_match_kind(path);
        if (kind != FRESH_PAINT_KIND_NONE) {
            FILE *combined = open_combined_file(path, kind);
            if (combined) {
                return combined;
            }
        }
    }
    return g_real_fopen(path, mode);
}

__attribute__((visibility("default")))
FILE *fopen64(const char *path, const char *mode) {
    pthread_once(&g_init_once, init_hook);
    if (!g_real_fopen64) {
        return fopen(path, mode);
    }
    if (atomic_load_explicit(&g_is_vrserver, memory_order_acquire) &&
        fresh_paint_is_readonly_mode(mode)) {
        fresh_paint_kind_t kind = fresh_paint_match_kind(path);
        if (kind != FRESH_PAINT_KIND_NONE) {
            FILE *combined = open_combined_file(path, kind);
            if (combined) {
                return combined;
            }
        }
    }
    return g_real_fopen64(path, mode);
}
