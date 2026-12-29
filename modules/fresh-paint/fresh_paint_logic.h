#ifndef CORNICE_FRESH_PAINT_LOGIC_H
#define CORNICE_FRESH_PAINT_LOGIC_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include <sys/types.h>

#define FRESH_PAINT_MAX_ORIG_BYTES   (16u * 1024u * 1024u)
#define FRESH_PAINT_MAX_APPEND_BYTES (2u * 1024u * 1024u)

typedef enum {
    FRESH_PAINT_KIND_NONE = 0,
    FRESH_PAINT_KIND_CSS = 1,
    FRESH_PAINT_KIND_JS = 2,
} fresh_paint_kind_t;

static inline bool fresh_paint_has_suffix(const char *s, const char *suffix) {
    if (!s || !suffix) {
        return false;
    }
    size_t slen = strlen(s);
    size_t flen = strlen(suffix);
    return slen >= flen && memcmp(s + slen - flen, suffix, flen) == 0;
}

static inline fresh_paint_kind_t fresh_paint_match_kind(const char *path) {
    if (!path) {
        return FRESH_PAINT_KIND_NONE;
    }
    if (fresh_paint_has_suffix(path, "/dashboard/css/systemui.css")) {
        return FRESH_PAINT_KIND_CSS;
    }
    if (fresh_paint_has_suffix(path, "/dashboard/systemui.js")) {
        return FRESH_PAINT_KIND_JS;
    }
    return FRESH_PAINT_KIND_NONE;
}

static inline bool fresh_paint_is_readonly_mode(const char *mode) {
    return mode != NULL && mode[0] == 'r' && strchr(mode, '+') == NULL;
}

static inline bool fresh_paint_patch_stat_values(
    off_t *st_size,
    time_t *st_mtime_sec,
    size_t extra_len,
    uint32_t extra_tag
) {
    if (!st_size || !st_mtime_sec) {
        return false;
    }
    if (*st_size < 0 || (uint64_t)(*st_size) > FRESH_PAINT_MAX_ORIG_BYTES) {
        return false;
    }
    if (extra_len == 0 || extra_len > FRESH_PAINT_MAX_APPEND_BYTES) {
        return false;
    }
    *st_size += (off_t)(1u + extra_len);

    /* Mix a deterministic past-bounded offset into st_mtime so HTTP Etag and
     * Last-Modified change across updates without ever producing future dates or 0. */
    uint32_t mix = extra_tag ^ (uint32_t)(extra_len * 2654435761u);
    int64_t offset = (int64_t)(mix % 86400u) + 1;
    int64_t orig = (int64_t)(*st_mtime_sec);
    if (orig > offset) {
        *st_mtime_sec = (time_t)(orig - offset);
    } else if (orig > 1) {
        *st_mtime_sec = (time_t)(orig - 1);
    } else {
        *st_mtime_sec = (time_t)(offset + 1);
    }
    return true;
}

#endif /* CORNICE_FRESH_PAINT_LOGIC_H */
