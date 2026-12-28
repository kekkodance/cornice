#ifndef CORNICE_ARCTURUS_MATH_H
#define CORNICE_ARCTURUS_MATH_H

#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

/*
 * Cornice Arcturus Tweaks: pure C helpers for IMX616 White Balance control
 * and Holiday Mode front-camera LED preview.
 * Zero fscanf/sscanf/strtod calls for GLIBC <= 2.34 and locale safety.
 *
 * IMX616 factory calibration table in libAV1ExternalCameraProvider.so spans
 * 2818 K (warm tungsten, high blue gain) .. 7000 K (overcast, high red gain)
 * with neutral indoor balance centered around 4487 K.
 */

#define ARCTURUS_WB_MIN_K           2800
#define ARCTURUS_WB_MAX_K           7000
#define ARCTURUS_WB_DEFAULT_K       4500
#define ARCTURUS_WB_TAMED_MIN_K     3500
#define ARCTURUS_WB_TAMED_MAX_K     5500
#define ARCTURUS_WB_STEP_K          50

/* Notification HUD overlays (com.arcturusvision.CameraPreview.ir-countdown.0 / .1) */
#define ARCTURUS_NOTIF_MIN_PCT      20
#define ARCTURUS_NOTIF_MAX_PCT      120
#define ARCTURUS_NOTIF_DEFAULT_PCT  100
#define ARCTURUS_NOTIF_STEP_PCT     5
#define ARCTURUS_NOTIF_BASE_WIDTH_M 0.55f

/* Verified offsets in AV1ProviderDeckardCaptureSource 92-byte ISP config struct */
#define ARCTURUS_ISP_CFG_SIZE       92
#define ARCTURUS_ISP_OFF_WB_EN      40
#define ARCTURUS_ISP_OFF_MANUAL_K   48
#define ARCTURUS_ISP_OFF_AUTO_WB    56
#define ARCTURUS_ISP_OFF_AWB_LOCKED 57
#define ARCTURUS_ISP_SMOOTH_DELTA   0x124
#define ARCTURUS_ISP_APPLIED_DELTA  0x120

enum {
    ARCTURUS_WB_AUTO   = 0,
    ARCTURUS_WB_TAMED  = 1,
    ARCTURUS_WB_MANUAL = 2
};

typedef struct {
    int wb_enabled;
    int led_preview_enabled;
    int wb_mode;
    int wb_kelvin;
    int wb_tamed_min;
    int wb_tamed_max;
    int notif_size_enabled;
    int notif_size_pct;
} arcturus_wb_config_t;

typedef struct {
    int present;
    int powered;
    char effect[32];
    int left_enable;
    int left_r, left_g, left_b;
    int left_brightness;
    int right_enable;
    int right_r, right_g, right_b;
    int right_brightness;
    int timing_ms[4];
    int valid;
} arcturus_led_status_t;

static inline double arcturus_clamp_d(double v, double lo, double hi) {
    if (v < lo) return lo;
    if (v > hi) return hi;
    return v;
}

static inline float arcturus_clamp_f(float v, float lo, float hi) {
    if (v < lo) return lo;
    if (v > hi) return hi;
    return v;
}

static inline int arcturus_clamp_i(int v, int lo, int hi) {
    if (v < lo) return lo;
    if (v > hi) return hi;
    return v;
}

static inline int arcturus_round_kelvin(double k) {
    int clamped = arcturus_clamp_i((int)llround(k), ARCTURUS_WB_MIN_K, ARCTURUS_WB_MAX_K);
    int rem = clamped % ARCTURUS_WB_STEP_K;
    if (rem >= (ARCTURUS_WB_STEP_K / 2)) {
        clamped += (ARCTURUS_WB_STEP_K - rem);
    } else {
        clamped -= rem;
    }
    return arcturus_clamp_i(clamped, ARCTURUS_WB_MIN_K, ARCTURUS_WB_MAX_K);
}

static inline int arcturus_round_notif_pct(double pct) {
    int clamped = arcturus_clamp_i((int)llround(pct), ARCTURUS_NOTIF_MIN_PCT, ARCTURUS_NOTIF_MAX_PCT);
    int rem = clamped % ARCTURUS_NOTIF_STEP_PCT;
    if (rem >= ((ARCTURUS_NOTIF_STEP_PCT + 1) / 2)) {
        clamped += (ARCTURUS_NOTIF_STEP_PCT - rem);
    } else {
        clamped -= rem;
    }
    return arcturus_clamp_i(clamped, ARCTURUS_NOTIF_MIN_PCT, ARCTURUS_NOTIF_MAX_PCT);
}

static inline float arcturus_notif_width_meters(int pct, int enabled) {
    if (!enabled) return ARCTURUS_NOTIF_BASE_WIDTH_M;
    int p = arcturus_round_notif_pct((double)pct);
    return ARCTURUS_NOTIF_BASE_WIDTH_M * ((float)p / 100.0f);
}

static inline void arcturus_wb_config_default(arcturus_wb_config_t *cfg) {
    if (!cfg) return;
    cfg->wb_enabled = 1;
    cfg->led_preview_enabled = 1;
    cfg->wb_mode = ARCTURUS_WB_AUTO;
    cfg->wb_kelvin = ARCTURUS_WB_DEFAULT_K;
    cfg->wb_tamed_min = ARCTURUS_WB_TAMED_MIN_K;
    cfg->wb_tamed_max = ARCTURUS_WB_TAMED_MAX_K;
    cfg->notif_size_enabled = 1;
    cfg->notif_size_pct = ARCTURUS_NOTIF_DEFAULT_PCT;
}

static inline const char *arcturus_wb_mode_name(int mode) {
    switch (mode) {
        case ARCTURUS_WB_TAMED:  return "tamed";
        case ARCTURUS_WB_MANUAL: return "manual";
        default:                 return "auto";
    }
}

static inline int arcturus_parse_wb_mode(const char *s) {
    if (!s) return ARCTURUS_WB_AUTO;
    while (*s == ' ' || *s == '\t') s++;
    if (strncmp(s, "tamed", 5) == 0) return ARCTURUS_WB_TAMED;
    if (strncmp(s, "manual", 6) == 0) return ARCTURUS_WB_MANUAL;
    return ARCTURUS_WB_AUTO;
}

static inline int arcturus_parse_i64(const char *s, int64_t *out, const char **endp) {
    if (!s || !out) return 0;
    while (*s == ' ' || *s == '\t') s++;
    int neg = 0;
    if (*s == '-') {
        neg = 1;
        s++;
    } else if (*s == '+') {
        s++;
    }
    if (*s < '0' || *s > '9') return 0;
    uint64_t acc = 0;
    while (*s >= '0' && *s <= '9') {
        if (acc < 900000000000000000ULL) {
            acc = acc * 10ULL + (uint64_t)(*s - '0');
        }
        s++;
    }
    *out = neg ? -(int64_t)acc : (int64_t)acc;
    if (endp) *endp = s;
    return 1;
}

static inline int arcturus_parse_int(const char *s, int *out, const char **endp) {
    int64_t v = 0;
    if (!arcturus_parse_i64(s, &v, endp)) return 0;
    *out = (int)v;
    return 1;
}

static inline void arcturus_parse_wb_config(const char *buf, arcturus_wb_config_t *cfg) {
    if (!cfg) return;
    arcturus_wb_config_default(cfg);
    if (!buf) return;

    const char *p = buf;
    while (*p) {
        const char *eol = strchr(p, '\n');
        if (strncmp(p, "wb_enabled=", 11) == 0) {
            int v = 1;
            if (arcturus_parse_int(p + 11, &v, NULL)) cfg->wb_enabled = v ? 1 : 0;
        } else if (strncmp(p, "led_preview_enabled=", 20) == 0) {
            int v = 1;
            if (arcturus_parse_int(p + 20, &v, NULL)) cfg->led_preview_enabled = v ? 1 : 0;
        } else if (strncmp(p, "wb_mode=", 8) == 0) {
            cfg->wb_mode = arcturus_parse_wb_mode(p + 8);
        } else if (strncmp(p, "wb_kelvin=", 10) == 0) {
            int v = ARCTURUS_WB_DEFAULT_K;
            if (arcturus_parse_int(p + 10, &v, NULL)) {
                cfg->wb_kelvin = arcturus_round_kelvin((double)v);
            }
        } else if (strncmp(p, "wb_tamed_min=", 13) == 0) {
            int v = ARCTURUS_WB_TAMED_MIN_K;
            if (arcturus_parse_int(p + 13, &v, NULL)) {
                cfg->wb_tamed_min = arcturus_clamp_i(v, ARCTURUS_WB_MIN_K, ARCTURUS_WB_MAX_K - 200);
            }
        } else if (strncmp(p, "wb_tamed_max=", 13) == 0) {
            int v = ARCTURUS_WB_TAMED_MAX_K;
            if (arcturus_parse_int(p + 13, &v, NULL)) {
                cfg->wb_tamed_max = arcturus_clamp_i(v, ARCTURUS_WB_MIN_K + 200, ARCTURUS_WB_MAX_K);
            }
        } else if (strncmp(p, "notif_size_enabled=", 19) == 0) {
            int v = 1;
            if (arcturus_parse_int(p + 19, &v, NULL)) cfg->notif_size_enabled = v ? 1 : 0;
        } else if (strncmp(p, "notif_size_pct=", 15) == 0) {
            int v = ARCTURUS_NOTIF_DEFAULT_PCT;
            if (arcturus_parse_int(p + 15, &v, NULL)) {
                cfg->notif_size_pct = arcturus_round_notif_pct((double)v);
            }
        }
        if (!eol) break;
        p = eol + 1;
    }

    if (cfg->wb_tamed_max < cfg->wb_tamed_min + 200) {
        cfg->wb_tamed_min = ARCTURUS_WB_TAMED_MIN_K;
        cfg->wb_tamed_max = ARCTURUS_WB_TAMED_MAX_K;
    }
}

/*
 * Overlay White Balance settings onto a loaded 92-byte ISP config snapshot.
 * Returns 1 if the buffer looked like a valid ISP config struct, 0 otherwise.
 */
static inline int arcturus_apply_wb_overlay(
    uint8_t *cfg_bytes,
    size_t cfg_size,
    const arcturus_wb_config_t *wb,
    int *dirty_flag
) {
    if (!cfg_bytes || cfg_size != ARCTURUS_ISP_CFG_SIZE || !wb) return 0;
    if (cfg_bytes[ARCTURUS_ISP_OFF_WB_EN] > 1 ||
        cfg_bytes[ARCTURUS_ISP_OFF_AUTO_WB] > 1 ||
        cfg_bytes[ARCTURUS_ISP_OFF_AWB_LOCKED] > 1) {
        return 0;
    }

    if (!wb->wb_enabled || wb->wb_mode == ARCTURUS_WB_AUTO) {
        if (dirty_flag && *dirty_flag) {
            if (cfg_bytes[ARCTURUS_ISP_OFF_AUTO_WB] == 0) {
                cfg_bytes[ARCTURUS_ISP_OFF_AUTO_WB] = 1;
                cfg_bytes[ARCTURUS_ISP_OFF_AWB_LOCKED] = 0;
            } else {
                *dirty_flag = 0;
            }
        }
        return 1;
    }

    if (wb->wb_mode == ARCTURUS_WB_MANUAL) {
        float target_k = (float)arcturus_clamp_i(wb->wb_kelvin, ARCTURUS_WB_MIN_K, ARCTURUS_WB_MAX_K);
        cfg_bytes[ARCTURUS_ISP_OFF_WB_EN] = 1;
        memcpy(cfg_bytes + ARCTURUS_ISP_OFF_MANUAL_K, &target_k, sizeof(float));
        cfg_bytes[ARCTURUS_ISP_OFF_AUTO_WB] = 0;
        cfg_bytes[ARCTURUS_ISP_OFF_AWB_LOCKED] = 0;
        if (dirty_flag) *dirty_flag = 1;
        return 1;
    }

    /* ARCTURUS_WB_TAMED: keep Auto WB running, clamped externally on smoothed_cct */
    if (cfg_bytes[ARCTURUS_ISP_OFF_AUTO_WB] == 0) {
        cfg_bytes[ARCTURUS_ISP_OFF_AUTO_WB] = 1;
        cfg_bytes[ARCTURUS_ISP_OFF_AWB_LOCKED] = 0;
    }
    if (dirty_flag) *dirty_flag = 1;
    return 1;
}

static inline int arcturus_is_plausible_cct(float k) {
    return isfinite(k) && k >= 1500.0f && k <= 12000.0f;
}

static inline int arcturus_parse_led_status(const char *buf, arcturus_led_status_t *out) {
    if (!buf || !out) return 0;
    memset(out, 0, sizeof(*out));
    snprintf(out->effect, sizeof(out->effect), "static");
    out->timing_ms[0] = 630;
    out->timing_ms[1] = 315;
    out->timing_ms[2] = 630;
    out->timing_ms[3] = 315;

    const char *p;
    const char *end;
    int got_any = 0;
    if ((p = strstr(buf, "present=")) != NULL && arcturus_parse_int(p + 8, &out->present, NULL)) {
        got_any = 1;
    }
    if ((p = strstr(buf, "powered=")) != NULL) {
        (void)arcturus_parse_int(p + 8, &out->powered, NULL);
    }
    if ((p = strstr(buf, "effect=")) != NULL) {
        const char *s = p + 7;
        size_t i = 0;
        while (s[i] && s[i] != ' ' && s[i] != '\n' && s[i] != '\r' && i + 1 < sizeof(out->effect)) {
            out->effect[i] = s[i];
            i++;
        }
        out->effect[i] = '\0';
    }
    if ((p = strstr(buf, "left_enable=")) != NULL && arcturus_parse_int(p + 12, &out->left_enable, NULL)) {
        got_any = 1;
    }
    if ((p = strstr(buf, "left_rgb=")) != NULL) {
        if (arcturus_parse_int(p + 9, &out->left_r, &end) &&
            arcturus_parse_int(end, &out->left_g, &end)) {
            (void)arcturus_parse_int(end, &out->left_b, NULL);
        }
    }
    if ((p = strstr(buf, "left_brightness=")) != NULL) {
        (void)arcturus_parse_int(p + 16, &out->left_brightness, NULL);
    }
    if ((p = strstr(buf, "right_enable=")) != NULL && arcturus_parse_int(p + 13, &out->right_enable, NULL)) {
        got_any = 1;
    }
    if ((p = strstr(buf, "right_rgb=")) != NULL) {
        if (arcturus_parse_int(p + 10, &out->right_r, &end) &&
            arcturus_parse_int(end, &out->right_g, &end)) {
            (void)arcturus_parse_int(end, &out->right_b, NULL);
        }
    }
    if ((p = strstr(buf, "right_brightness=")) != NULL) {
        (void)arcturus_parse_int(p + 17, &out->right_brightness, NULL);
    }
    if ((p = strstr(buf, "timing_ms=")) != NULL) {
        if (arcturus_parse_int(p + 10, &out->timing_ms[0], &end) &&
            arcturus_parse_int(end, &out->timing_ms[1], &end) &&
            arcturus_parse_int(end, &out->timing_ms[2], &end)) {
            (void)arcturus_parse_int(end, &out->timing_ms[3], NULL);
        }
    }
    out->valid = got_any;
    return got_any;
}

static inline double arcturus_effect_envelope(const arcturus_led_status_t *st, uint64_t now_ms) {
    if (!st || !st->valid) return 0.0;
    if (strcmp(st->effect, "static") == 0 || strcmp(st->effect, "solid") == 0) {
        return 1.0;
    }
    int t_rise = st->timing_ms[0] > 0 ? st->timing_ms[0] : 630;
    int t_on = st->timing_ms[1] >= 0 ? st->timing_ms[1] : 315;
    int t_fall = st->timing_ms[2] > 0 ? st->timing_ms[2] : 630;
    int t_off = st->timing_ms[3] >= 0 ? st->timing_ms[3] : 315;
    int period = t_rise + t_on + t_fall + t_off;
    if (period <= 0) return 1.0;
    int pos = (int)(now_ms % (uint64_t)period);

    if (strcmp(st->effect, "blink") == 0) {
        return pos < (t_rise + t_on) ? 1.0 : 0.0;
    }
    if (pos < t_rise) {
        return (double)pos / (double)t_rise;
    }
    pos -= t_rise;
    if (pos < t_on) {
        return 1.0;
    }
    pos -= t_on;
    if (pos < t_fall) {
        return 1.0 - ((double)pos / (double)t_fall);
    }
    return 0.0;
}

#endif /* CORNICE_ARCTURUS_MATH_H */
