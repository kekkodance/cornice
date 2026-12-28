#define _GNU_SOURCE
#include "arcturus_math.h"

#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

/*
 * Cornice Arcturus Tweaks: native GTK3 UI injection + IMX616 White Balance
 * control + Holiday Mode live camera LED preview for Arcturus CameraControl.
 *
 * - Activates ONLY when /proc/self/exe basename is "CameraControl" or "CameraSwitch".
 * - Resolves GTK3 / GLib / GObject / Cairo symbols dynamically via dlsym(RTLD_DEFAULT)
 *   so there are zero build-time GTK/Cairo dev dependencies.
 * - Feature 1 (White Balance): interposes __atomic_load(92, ...) on
 *   AV1ProviderDeckardCaptureSource's 92-byte ISP config struct (Auto / Tamed /
 *   Manual Kelvin 2800..7000 K using Arcturus's own factory IMX616 CCM + WB gains)
 *   and injects native matching controls right below Vertical framing in
 *   CameraControl's Passthrough settings card.
 * - Feature 2 (Holiday Mode LED Preview): injects a clean Cairo GtkDrawingArea at
 *   the bottom of the Holiday Mode page, polling arcimx616 led_status at ~30 FPS
 *   ONLY while visible.
 */

#ifndef M_PI
#define M_PI 3.14159265358979323846
#endif

#define LED_STATUS_PATH "/sys/bus/i2c/drivers/arcimx616/0-001a/led_status"
#define OPENVR_LIB_PATH "/opt/steamvr/bin/linuxarm64/libopenvr_api.so"
#define NOTIF_OVERLAY_KEY_0 "com.arcturusvision.CameraPreview.ir-countdown.0"
#define NOTIF_OVERLAY_KEY_1 "com.arcturusvision.CameraPreview.ir-countdown.1"

/* ---- Minimal opaque GLib / GTK3 / Cairo ABI definitions ---- */
typedef int gboolean;
typedef int gint;
typedef unsigned int guint;
typedef unsigned long gulong;
typedef double gdouble;
typedef void *gpointer;
typedef unsigned long GType;
typedef int GtkOrientation;
typedef int GtkPositionType;
typedef int GtkAlign;
typedef int GtkSizeGroupMode;

typedef struct _GList {
    gpointer data;
    struct _GList *next;
    struct _GList *prev;
} GList;

typedef struct _GtkWidget GtkWidget;
typedef struct _GtkContainer GtkContainer;
typedef struct _GtkBox GtkBox;
typedef struct _GtkLabel GtkLabel;
typedef struct _GtkButton GtkButton;
typedef struct _GtkRange GtkRange;
typedef struct _GtkScale GtkScale;
typedef struct _GtkStyleContext GtkStyleContext;
typedef struct _GtkSizeGroup GtkSizeGroup;
typedef struct _GtkWindow GtkWindow;
typedef struct _GtkScrolledWindow GtkScrolledWindow;
typedef struct _GtkAdjustment GtkAdjustment;
typedef struct _cairo cairo_t;
typedef struct _cairo_pattern cairo_pattern_t;

typedef gboolean (*GSourceFunc)(gpointer data);
typedef void (*GCallback)(void);
typedef void (*GClosureNotify)(gpointer data, gpointer closure);

enum {
    GTK_ORIENTATION_HORIZONTAL = 0,
    GTK_ORIENTATION_VERTICAL = 1,
    GTK_POS_RIGHT = 1,
    GTK_ALIGN_FILL = 0,
    GTK_ALIGN_CENTER = 3,
    GTK_SIZE_GROUP_HORIZONTAL = 1
};

/* ---- Dynamic GTK3 / GLib / Cairo function pointers ---- */
static struct {
    int loaded;
    int ok;
    /* GLib / GObject */
    guint (*g_timeout_add)(guint interval, GSourceFunc fn, gpointer data);
    guint (*g_idle_add)(GSourceFunc fn, gpointer data);
    gboolean (*g_source_remove)(guint tag);
    void (*g_list_free)(GList *list);
    gpointer (*g_object_get_data)(gpointer obj, const char *key);
    void (*g_object_set_data)(gpointer obj, const char *key, gpointer data);
    void (*g_object_unref)(gpointer obj);
    gulong (*g_signal_connect_data)(gpointer inst, const char *sig, GCallback cb, gpointer data, GClosureNotify destroy, int flags);
    gboolean (*g_type_check_instance_is_a)(gpointer inst, GType iface_type);
    /* GTK3 */
    GList *(*gtk_window_list_toplevels)(void);
    GType (*gtk_container_get_type)(void);
    GType (*gtk_box_get_type)(void);
    GType (*gtk_label_get_type)(void);
    GType (*gtk_button_get_type)(void);
    GType (*gtk_range_get_type)(void);
    GType (*gtk_window_get_type)(void);
    GType (*gtk_scrolled_window_get_type)(void);
    GList *(*gtk_container_get_children)(GtkContainer *container);
    GtkWidget *(*gtk_widget_get_parent)(GtkWidget *widget);
    void (*gtk_widget_show)(GtkWidget *widget);
    void (*gtk_widget_set_visible)(GtkWidget *widget, gboolean visible);
    void (*gtk_widget_set_no_show_all)(GtkWidget *widget, gboolean no_show_all);
    void (*gtk_widget_set_sensitive)(GtkWidget *widget, gboolean sensitive);
    gboolean (*gtk_widget_is_sensitive)(GtkWidget *widget);
    void (*gtk_widget_set_hexpand)(GtkWidget *widget, gboolean expand);
    void (*gtk_widget_set_halign)(GtkWidget *widget, GtkAlign align);
    void (*gtk_widget_set_valign)(GtkWidget *widget, GtkAlign align);
    void (*gtk_widget_set_margin_top)(GtkWidget *widget, gint margin);
    void (*gtk_widget_set_margin_bottom)(GtkWidget *widget, gint margin);
    void (*gtk_widget_set_size_request)(GtkWidget *widget, gint w, gint h);
    void (*gtk_widget_get_size_request)(GtkWidget *widget, gint *w, gint *h);
    void (*gtk_window_get_default_size)(GtkWindow *win, gint *w, gint *h);
    void (*gtk_window_resize)(GtkWindow *win, gint w, gint h);
    GtkAdjustment *(*gtk_scrolled_window_get_vadjustment)(GtkScrolledWindow *sw);
    gdouble (*gtk_adjustment_get_upper)(GtkAdjustment *adj);
    gdouble (*gtk_adjustment_get_page_size)(GtkAdjustment *adj);
    gboolean (*gtk_widget_get_mapped)(GtkWidget *widget);
    gboolean (*gtk_widget_is_visible)(GtkWidget *widget);
    int (*gtk_widget_get_allocated_width)(GtkWidget *widget);
    int (*gtk_widget_get_allocated_height)(GtkWidget *widget);
    void (*gtk_widget_queue_draw)(GtkWidget *widget);
    GtkStyleContext *(*gtk_widget_get_style_context)(GtkWidget *widget);
    void (*gtk_style_context_add_class)(GtkStyleContext *ctx, const char *cls);
    void (*gtk_style_context_remove_class)(GtkStyleContext *ctx, const char *cls);
    gboolean (*gtk_style_context_has_class)(GtkStyleContext *ctx, const char *cls);
    GtkWidget *(*gtk_box_new)(GtkOrientation orientation, gint spacing);
    gint (*gtk_box_get_spacing)(GtkBox *box);
    void (*gtk_box_pack_start)(GtkBox *box, GtkWidget *child, gboolean expand, gboolean fill, guint padding);
    void (*gtk_box_pack_end)(GtkBox *box, GtkWidget *child, gboolean expand, gboolean fill, guint padding);
    void (*gtk_box_reorder_child)(GtkBox *box, GtkWidget *child, gint position);
    GtkWidget *(*gtk_label_new)(const char *str);
    const char *(*gtk_label_get_text)(GtkLabel *label);
    void (*gtk_label_set_xalign)(GtkLabel *label, float xalign);
    GtkWidget *(*gtk_button_new_with_label)(const char *label);
    void (*gtk_button_set_label)(GtkButton *button, const char *label);
    GtkWidget *(*gtk_scale_new_with_range)(GtkOrientation orientation, gdouble min, gdouble max, gdouble step);
    void (*gtk_scale_set_digits)(GtkScale *scale, gint digits);
    void (*gtk_scale_set_value_pos)(GtkScale *scale, GtkPositionType pos);
    gdouble (*gtk_range_get_value)(GtkRange *range);
    void (*gtk_range_set_value)(GtkRange *range, gdouble value);
    GtkWidget *(*gtk_drawing_area_new)(void);
    GtkSizeGroup *(*gtk_size_group_new)(GtkSizeGroupMode mode);
    void (*gtk_size_group_add_widget)(GtkSizeGroup *group, GtkWidget *widget);
    /* Cairo */
    void (*cairo_save)(cairo_t *cr);
    void (*cairo_restore)(cairo_t *cr);
    void (*cairo_new_sub_path)(cairo_t *cr);
    void (*cairo_close_path)(cairo_t *cr);
    void (*cairo_move_to)(cairo_t *cr, double x, double y);
    void (*cairo_line_to)(cairo_t *cr, double x, double y);
    void (*cairo_curve_to)(cairo_t *cr, double x1, double y1, double x2, double y2, double x3, double y3);
    void (*cairo_arc)(cairo_t *cr, double xc, double yc, double radius, double angle1, double angle2);
    void (*cairo_set_source_rgb)(cairo_t *cr, double r, double g, double b);
    void (*cairo_set_source_rgba)(cairo_t *cr, double r, double g, double b, double a);
    void (*cairo_set_source)(cairo_t *cr, cairo_pattern_t *source);
    void (*cairo_set_line_width)(cairo_t *cr, double width);
    void (*cairo_fill)(cairo_t *cr);
    void (*cairo_fill_preserve)(cairo_t *cr);
    void (*cairo_stroke)(cairo_t *cr);
    cairo_pattern_t *(*cairo_pattern_create_radial)(double cx0, double cy0, double r0, double cx1, double cy1, double r1);
    void (*cairo_pattern_add_color_stop_rgba)(cairo_pattern_t *pat, double offset, double r, double g, double b, double a);
    void (*cairo_pattern_destroy)(cairo_pattern_t *pat);
} g_ui;

/* ---- Real symbols ---- */
typedef void (*atomic_load_fn_t)(size_t, const volatile void *, void *, int);
typedef void (*show_all_fn_t)(GtkWidget *);
typedef int (*app_run_fn_t)(gpointer, int, char **);
typedef void *(*vr_get_generic_interface_fn_t)(const char *, int *);
typedef int (*vr_find_overlay_fn_t)(void *, const char *, uint64_t *);
typedef int (*vr_set_width_fn_t)(void *, uint64_t, float);
typedef int (*vr_get_width_fn_t)(void *, uint64_t, float *);

static _Atomic(atomic_load_fn_t) g_real_atomic_load = NULL;
static show_all_fn_t real_gtk_widget_show_all = NULL;
static app_run_fn_t real_g_application_run = NULL;

/* ---- Shared runtime state ---- */
static _Atomic int g_active = 0;
static _Atomic int g_wb_enabled = 1;
static _Atomic int g_led_preview_enabled = 1;
static _Atomic int g_wb_mode = ARCTURUS_WB_AUTO;
static _Atomic int g_wb_kelvin = ARCTURUS_WB_DEFAULT_K;
static _Atomic int g_wb_tamed_min = ARCTURUS_WB_TAMED_MIN_K;
static _Atomic int g_wb_tamed_max = ARCTURUS_WB_TAMED_MAX_K;
static _Atomic int g_notif_size_enabled = 1;
static _Atomic int g_notif_size_pct = ARCTURUS_NOTIF_DEFAULT_PCT;
static _Atomic int g_wb_dirty = 0;
static _Atomic int g_wb_tamed_kick = 0;
static _Atomic int g_live_cct_k = 0;
static _Atomic int g_timer_installed = 0;
static _Atomic uintptr_t g_av1_known_pc = 0;
static _Atomic uintptr_t g_non_av1_pc = 0;

static time_t g_cfg_mtime_sec = 0;
static long g_cfg_mtime_nsec = 0;
static off_t g_cfg_size = -1;
static ino_t g_cfg_ino = 0;
static int g_syncing_wb = 0;
static int g_syncing_notif = 0;
static int g_notif_width_dirty = 0;
static int g_last_win_height = 0;
static int g_extra_overflow_h = 0;
static int g_win_height_capped = 0;
static int g_last_pub_k = -1;
static int g_last_pub_mode = -1;
static int g_last_pub_manual_k = -1;

typedef struct {
    GtkWidget *root_box;
    GtkWidget *ref_scale;
    GtkWidget *scrolled_win;
    GtkWidget *btn_auto;
    GtkWidget *btn_tamed;
    GtkWidget *btn_manual;
    GtkWidget *action_btn;
    GtkWidget *scale;
} wb_ui_instance_t;

typedef struct {
    GtkWidget *root_box;
    GtkWidget *reset_btn;
    GtkWidget *scale;
} notif_ui_instance_t;

typedef struct {
    GtkWidget *root_box;
    GtkWidget *drawing_area;
    arcturus_led_status_t last_status;
    int has_status;
    guint timer_id;
    uint64_t last_poll_ms;
} led_preview_instance_t;

#define MAX_UI_INSTANCES 8
static wb_ui_instance_t g_wb_uis[MAX_UI_INSTANCES];
static int g_wb_ui_count = 0;
static notif_ui_instance_t g_notif_uis[MAX_UI_INSTANCES];
static int g_notif_ui_count = 0;
static led_preview_instance_t g_previews[MAX_UI_INSTANCES];
static int g_preview_count = 0;

static uint64_t now_monotonic_ms(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) return 0;
    return (uint64_t)ts.tv_sec * 1000ULL + (uint64_t)(ts.tv_nsec / 1000000L);
}

static int is_camera_control_exe(void) {
    char exe[512];
    ssize_t n = readlink("/proc/self/exe", exe, sizeof(exe) - 1);
    if (n <= 0) return 0;
    exe[n] = '\0';
    const char *base = strrchr(exe, '/');
    base = base ? base + 1 : exe;
    return strcmp(base, "CameraControl") == 0 || strcmp(base, "CameraSwitch") == 0;
}

static void get_config_path(char *dst, size_t dst_sz) {
    const char *xdg = getenv("XDG_CONFIG_HOME");
    if (xdg && xdg[0] == '/') {
        snprintf(dst, dst_sz, "%s/cornice/arcturus-tweaks.conf", xdg);
        return;
    }
    const char *home = getenv("HOME");
    if (home && home[0] == '/') {
        snprintf(dst, dst_sz, "%s/.config/cornice/arcturus-tweaks.conf", home);
        return;
    }
    dst[0] = '\0';
}

static void get_wb_status_path(char *dst, size_t dst_sz, char *tmp, size_t tmp_sz) {
    const char *xdg = getenv("XDG_RUNTIME_DIR");
    if (xdg && xdg[0] == '/') {
        snprintf(dst, dst_sz, "%s/cornice-arcturus-wb", xdg);
        snprintf(tmp, tmp_sz, "%s/.cornice-arcturus-wb.tmp.%ld", xdg, (long)getpid());
    } else {
        uid_t uid = getuid();
        snprintf(dst, dst_sz, "/run/user/%u/cornice-arcturus-wb", (unsigned)uid);
        snprintf(tmp, tmp_sz, "/run/user/%u/.cornice-arcturus-wb.tmp.%ld", (unsigned)uid, (long)getpid());
    }
}

static void ensure_parent_dir(const char *path) {
    char dir[512];
    snprintf(dir, sizeof(dir), "%s", path);
    char *slash = strrchr(dir, '/');
    if (slash && slash != dir) {
        *slash = '\0';
        (void)mkdir(dir, 0700);
    }
}

static int load_config_if_changed(int force) {
    char path[512];
    get_config_path(path, sizeof(path));
    if (!path[0]) return 0;

    struct stat st;
    if (stat(path, &st) != 0) return 0;
    if (!force &&
        st.st_mtim.tv_sec == g_cfg_mtime_sec &&
        st.st_mtim.tv_nsec == g_cfg_mtime_nsec &&
        st.st_size == g_cfg_size &&
        st.st_ino == g_cfg_ino) {
        return 0;
    }

    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    char buf[1024];
    ssize_t n = read(fd, buf, sizeof(buf) - 1);
    close(fd);
    if (n <= 0) return 0;
    buf[n] = '\0';

    g_cfg_mtime_sec = st.st_mtim.tv_sec;
    g_cfg_mtime_nsec = st.st_mtim.tv_nsec;
    g_cfg_size = st.st_size;
    g_cfg_ino = st.st_ino;

    arcturus_wb_config_t cfg;
    arcturus_parse_wb_config(buf, &cfg);

    int prev_wb_en = atomic_load_explicit(&g_wb_enabled, memory_order_relaxed);
    int prev_mode = atomic_load_explicit(&g_wb_mode, memory_order_relaxed);
    int prev_notif_en = atomic_load_explicit(&g_notif_size_enabled, memory_order_relaxed);
    int prev_notif_pct = atomic_load_explicit(&g_notif_size_pct, memory_order_relaxed);
    atomic_store_explicit(&g_wb_enabled, cfg.wb_enabled, memory_order_relaxed);
    atomic_store_explicit(&g_led_preview_enabled, cfg.led_preview_enabled, memory_order_relaxed);
    atomic_store_explicit(&g_wb_kelvin, cfg.wb_kelvin, memory_order_relaxed);
    atomic_store_explicit(&g_wb_tamed_min, cfg.wb_tamed_min, memory_order_relaxed);
    atomic_store_explicit(&g_wb_tamed_max, cfg.wb_tamed_max, memory_order_relaxed);
    atomic_store_explicit(&g_notif_size_enabled, cfg.notif_size_enabled, memory_order_relaxed);
    atomic_store_explicit(&g_notif_size_pct, cfg.notif_size_pct, memory_order_relaxed);
    if (cfg.wb_mode == ARCTURUS_WB_TAMED && prev_mode != ARCTURUS_WB_TAMED) {
        atomic_store_explicit(&g_wb_tamed_kick, 1, memory_order_relaxed);
    }
    atomic_store_explicit(&g_wb_mode, cfg.wb_mode, memory_order_release);
    if (cfg.wb_enabled != prev_wb_en || cfg.notif_size_enabled != prev_notif_en) {
        g_extra_overflow_h = 0;
        g_win_height_capped = 0;
    }
    if (cfg.notif_size_enabled != prev_notif_en || cfg.notif_size_pct != prev_notif_pct ||
        (cfg.notif_size_enabled && cfg.notif_size_pct != ARCTURUS_NOTIF_DEFAULT_PCT)) {
        g_notif_width_dirty = 1;
    }
    return 1;
}

static void save_config(void) {
    char path[512];
    char tmp[560];
    get_config_path(path, sizeof(path));
    if (!path[0]) return;
    ensure_parent_dir(path);
    snprintf(tmp, sizeof(tmp), "%s.tmp.%ld", path, (long)getpid());

    int wb_on = atomic_load_explicit(&g_wb_enabled, memory_order_relaxed);
    int preview_on = atomic_load_explicit(&g_led_preview_enabled, memory_order_relaxed);
    int mode = atomic_load_explicit(&g_wb_mode, memory_order_relaxed);
    int kelvin = atomic_load_explicit(&g_wb_kelvin, memory_order_relaxed);
    int tmin = atomic_load_explicit(&g_wb_tamed_min, memory_order_relaxed);
    int tmax = atomic_load_explicit(&g_wb_tamed_max, memory_order_relaxed);
    int notif_on = atomic_load_explicit(&g_notif_size_enabled, memory_order_relaxed);
    int notif_pct = atomic_load_explicit(&g_notif_size_pct, memory_order_relaxed);

    char buf[320];
    int len = snprintf(
        buf,
        sizeof(buf),
        "wb_enabled=%d\n"
        "led_preview_enabled=%d\n"
        "wb_mode=%s\n"
        "wb_kelvin=%d\n"
        "wb_tamed_min=%d\n"
        "wb_tamed_max=%d\n"
        "notif_size_enabled=%d\n"
        "notif_size_pct=%d\n",
        wb_on,
        preview_on,
        arcturus_wb_mode_name(mode),
        kelvin,
        tmin,
        tmax,
        notif_on,
        notif_pct
    );
    if (len <= 0) return;

    int fd = open(tmp, O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
    if (fd < 0) return;
    ssize_t w = write(fd, buf, (size_t)len);
    close(fd);
    if (w == (ssize_t)len) {
        if (rename(tmp, path) == 0) {
            struct stat st;
            if (stat(path, &st) == 0) {
                g_cfg_mtime_sec = st.st_mtim.tv_sec;
                g_cfg_mtime_nsec = st.st_mtim.tv_nsec;
                g_cfg_size = st.st_size;
                g_cfg_ino = st.st_ino;
            }
        }
    } else {
        (void)unlink(tmp);
    }
}

static void publish_wb_runtime_status(void) {
    int live_k = atomic_load_explicit(&g_live_cct_k, memory_order_relaxed);
    int mode = atomic_load_explicit(&g_wb_mode, memory_order_relaxed);
    int manual_k = atomic_load_explicit(&g_wb_kelvin, memory_order_relaxed);
    if (live_k == g_last_pub_k && mode == g_last_pub_mode && manual_k == g_last_pub_manual_k) return;
    g_last_pub_k = live_k;
    g_last_pub_mode = mode;
    g_last_pub_manual_k = manual_k;

    char dst[512], tmp[560];
    get_wb_status_path(dst, sizeof(dst), tmp, sizeof(tmp));
    char buf[160];
    int len = snprintf(
        buf,
        sizeof(buf),
        "mode=%s\nlive_k=%d\nmanual_k=%d\n",
        arcturus_wb_mode_name(mode),
        live_k,
        manual_k
    );
    if (len <= 0) return;
    int fd = open(tmp, O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0644);
    if (fd < 0) return;
    ssize_t w = write(fd, buf, (size_t)len);
    close(fd);
    if (w == (ssize_t)len) {
        (void)rename(tmp, dst);
    } else {
        (void)unlink(tmp);
    }
}

static int read_live_led_status(arcturus_led_status_t *out) {
    int fd = open(LED_STATUS_PATH, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    char buf[512];
    ssize_t n = read(fd, buf, sizeof(buf) - 1);
    close(fd);
    if (n <= 0) return 0;
    buf[n] = '\0';
    return arcturus_parse_led_status(buf, out);
}

/* ---- Dynamic GTK3 / Cairo loader ---- */
#define LOAD_SYM(field)                                                      \
    do {                                                                     \
        *(void **)(&g_ui.field) = dlsym(RTLD_DEFAULT, #field);               \
        if (!g_ui.field) {                                                   \
            fprintf(stderr, "[cornice-arcturus] missing symbol: %s\n", #field); \
            return 0;                                                        \
        }                                                                    \
    } while (0)

static int ensure_ui_symbols(void) {
    if (g_ui.loaded) return g_ui.ok;
    g_ui.loaded = 1;

    LOAD_SYM(g_timeout_add);
    LOAD_SYM(g_idle_add);
    LOAD_SYM(g_source_remove);
    LOAD_SYM(g_list_free);
    LOAD_SYM(g_object_get_data);
    LOAD_SYM(g_object_set_data);
    LOAD_SYM(g_object_unref);
    LOAD_SYM(g_signal_connect_data);
    LOAD_SYM(g_type_check_instance_is_a);

    LOAD_SYM(gtk_window_list_toplevels);
    LOAD_SYM(gtk_container_get_type);
    LOAD_SYM(gtk_box_get_type);
    LOAD_SYM(gtk_label_get_type);
    LOAD_SYM(gtk_button_get_type);
    LOAD_SYM(gtk_range_get_type);
    LOAD_SYM(gtk_window_get_type);
    LOAD_SYM(gtk_scrolled_window_get_type);
    LOAD_SYM(gtk_container_get_children);
    LOAD_SYM(gtk_widget_get_parent);
    LOAD_SYM(gtk_widget_show);
    LOAD_SYM(gtk_widget_set_visible);
    LOAD_SYM(gtk_widget_set_no_show_all);
    LOAD_SYM(gtk_widget_set_sensitive);
    LOAD_SYM(gtk_widget_is_sensitive);
    LOAD_SYM(gtk_widget_set_hexpand);
    LOAD_SYM(gtk_widget_set_halign);
    LOAD_SYM(gtk_widget_set_valign);
    LOAD_SYM(gtk_widget_set_margin_top);
    LOAD_SYM(gtk_widget_set_margin_bottom);
    LOAD_SYM(gtk_widget_set_size_request);
    LOAD_SYM(gtk_widget_get_size_request);
    LOAD_SYM(gtk_window_get_default_size);
    LOAD_SYM(gtk_window_resize);
    LOAD_SYM(gtk_scrolled_window_get_vadjustment);
    LOAD_SYM(gtk_adjustment_get_upper);
    LOAD_SYM(gtk_adjustment_get_page_size);
    LOAD_SYM(gtk_widget_get_mapped);
    LOAD_SYM(gtk_widget_is_visible);
    LOAD_SYM(gtk_widget_get_allocated_width);
    LOAD_SYM(gtk_widget_get_allocated_height);
    LOAD_SYM(gtk_widget_queue_draw);
    LOAD_SYM(gtk_widget_get_style_context);
    LOAD_SYM(gtk_style_context_add_class);
    LOAD_SYM(gtk_style_context_remove_class);
    LOAD_SYM(gtk_style_context_has_class);
    LOAD_SYM(gtk_box_new);
    LOAD_SYM(gtk_box_get_spacing);
    LOAD_SYM(gtk_box_pack_start);
    LOAD_SYM(gtk_box_pack_end);
    LOAD_SYM(gtk_box_reorder_child);
    LOAD_SYM(gtk_label_new);
    LOAD_SYM(gtk_label_get_text);
    LOAD_SYM(gtk_label_set_xalign);
    LOAD_SYM(gtk_button_new_with_label);
    LOAD_SYM(gtk_button_set_label);
    LOAD_SYM(gtk_scale_new_with_range);
    LOAD_SYM(gtk_scale_set_digits);
    LOAD_SYM(gtk_scale_set_value_pos);
    LOAD_SYM(gtk_range_get_value);
    LOAD_SYM(gtk_range_set_value);
    LOAD_SYM(gtk_drawing_area_new);
    LOAD_SYM(gtk_size_group_new);
    LOAD_SYM(gtk_size_group_add_widget);

    LOAD_SYM(cairo_save);
    LOAD_SYM(cairo_restore);
    LOAD_SYM(cairo_new_sub_path);
    LOAD_SYM(cairo_close_path);
    LOAD_SYM(cairo_move_to);
    LOAD_SYM(cairo_line_to);
    LOAD_SYM(cairo_curve_to);
    LOAD_SYM(cairo_arc);
    LOAD_SYM(cairo_set_source_rgb);
    LOAD_SYM(cairo_set_source_rgba);
    LOAD_SYM(cairo_set_source);
    LOAD_SYM(cairo_set_line_width);
    LOAD_SYM(cairo_fill);
    LOAD_SYM(cairo_fill_preserve);
    LOAD_SYM(cairo_stroke);
    LOAD_SYM(cairo_pattern_create_radial);
    LOAD_SYM(cairo_pattern_add_color_stop_rgba);
    LOAD_SYM(cairo_pattern_destroy);

    g_ui.ok = 1;
    return 1;
}

static int widget_is_a(gpointer w, GType t) {
    return w && g_ui.g_type_check_instance_is_a(w, t);
}

/* ---- Feature 1: Native Passthrough White Balance Controls ---- */

static void set_btn_selected(GtkWidget *btn, int selected) {
    if (!btn) return;
    GtkStyleContext *ctx = g_ui.gtk_widget_get_style_context(btn);
    if (!ctx) return;
    if (selected) {
        g_ui.gtk_style_context_add_class(ctx, "passthrough-selected");
    } else {
        g_ui.gtk_style_context_remove_class(ctx, "passthrough-selected");
    }
}

static void sync_all_wb_uis(void) {
    int enabled = atomic_load_explicit(&g_wb_enabled, memory_order_relaxed);
    int mode = atomic_load_explicit(&g_wb_mode, memory_order_relaxed);
    int manual_k = atomic_load_explicit(&g_wb_kelvin, memory_order_relaxed);
    int live_k = atomic_load_explicit(&g_live_cct_k, memory_order_relaxed);
    int display_k = (mode == ARCTURUS_WB_MANUAL)
                        ? manual_k
                        : (live_k >= ARCTURUS_WB_MIN_K && live_k <= ARCTURUS_WB_MAX_K
                               ? arcturus_round_kelvin((double)live_k)
                               : manual_k);

    g_syncing_wb = 1;
    for (int i = 0; i < g_wb_ui_count; i++) {
        wb_ui_instance_t *ui = &g_wb_uis[i];
        if (!ui->root_box) continue;
        int color_active = ui->ref_scale ? (g_ui.gtk_widget_is_sensitive(ui->ref_scale) ? 1 : 0) : 1;
        g_ui.gtk_widget_set_visible(ui->root_box, enabled ? 1 : 0);
        set_btn_selected(ui->btn_auto, mode == ARCTURUS_WB_AUTO);
        set_btn_selected(ui->btn_tamed, mode == ARCTURUS_WB_TAMED);
        set_btn_selected(ui->btn_manual, mode == ARCTURUS_WB_MANUAL);
        g_ui.gtk_widget_set_sensitive(ui->btn_auto, color_active);
        g_ui.gtk_widget_set_sensitive(ui->btn_tamed, color_active);
        g_ui.gtk_widget_set_sensitive(ui->btn_manual, color_active);
        if (ui->action_btn) {
            g_ui.gtk_button_set_label(
                (GtkButton *)ui->action_btn,
                mode == ARCTURUS_WB_MANUAL ? "Reset" : "Lock"
            );
            g_ui.gtk_widget_set_sensitive(
                ui->action_btn,
                color_active && (mode == ARCTURUS_WB_MANUAL ? (manual_k != ARCTURUS_WB_DEFAULT_K ? 1 : 0) : 1)
            );
        }
        if (ui->scale) {
            g_ui.gtk_widget_set_sensitive(ui->scale, color_active);
            double cur = g_ui.gtk_range_get_value((GtkRange *)ui->scale);
            if (fabs(cur - (double)display_k) >= 25.0) {
                g_ui.gtk_range_set_value((GtkRange *)ui->scale, (double)display_k);
            }
        }
    }
    g_syncing_wb = 0;
}

static void select_wb_mode(int mode) {
    int prev = atomic_load_explicit(&g_wb_mode, memory_order_relaxed);
    if (mode == ARCTURUS_WB_MANUAL && prev != ARCTURUS_WB_MANUAL) {
        int live_k = atomic_load_explicit(&g_live_cct_k, memory_order_relaxed);
        if (live_k >= ARCTURUS_WB_MIN_K && live_k <= ARCTURUS_WB_MAX_K) {
            atomic_store_explicit(&g_wb_kelvin, arcturus_round_kelvin((double)live_k), memory_order_relaxed);
        }
    }
    if (mode == ARCTURUS_WB_TAMED && prev != ARCTURUS_WB_TAMED) {
        atomic_store_explicit(&g_wb_tamed_kick, 1, memory_order_relaxed);
    }
    atomic_store_explicit(&g_wb_mode, mode, memory_order_release);
    save_config();
    sync_all_wb_uis();
}

static void on_wb_auto_clicked(GtkWidget *btn, gpointer user_data) {
    (void)btn; (void)user_data;
    select_wb_mode(ARCTURUS_WB_AUTO);
}

static void on_wb_tamed_clicked(GtkWidget *btn, gpointer user_data) {
    (void)btn; (void)user_data;
    select_wb_mode(ARCTURUS_WB_TAMED);
}

static void on_wb_manual_clicked(GtkWidget *btn, gpointer user_data) {
    (void)btn; (void)user_data;
    select_wb_mode(ARCTURUS_WB_MANUAL);
}

static void on_wb_action_clicked(GtkWidget *btn, gpointer user_data) {
    (void)btn; (void)user_data;
    int mode = atomic_load_explicit(&g_wb_mode, memory_order_relaxed);
    if (mode == ARCTURUS_WB_MANUAL) {
        atomic_store_explicit(&g_wb_kelvin, ARCTURUS_WB_DEFAULT_K, memory_order_relaxed);
        save_config();
        sync_all_wb_uis();
    } else {
        select_wb_mode(ARCTURUS_WB_MANUAL);
    }
}

static void on_wb_kelvin_changed(GtkRange *range, gpointer user_data) {
    (void)user_data;
    if (g_syncing_wb) return;
    int k = arcturus_round_kelvin(g_ui.gtk_range_get_value(range));
    int prev_k = atomic_load_explicit(&g_wb_kelvin, memory_order_relaxed);
    int prev_mode = atomic_load_explicit(&g_wb_mode, memory_order_relaxed);
    if (k == prev_k && prev_mode == ARCTURUS_WB_MANUAL) return;
    atomic_store_explicit(&g_wb_kelvin, k, memory_order_relaxed);
    atomic_store_explicit(&g_wb_mode, ARCTURUS_WB_MANUAL, memory_order_release);
    save_config();
    sync_all_wb_uis();
}

static void on_ref_sensitive_changed(gpointer obj, gpointer pspec, gpointer user_data) {
    (void)obj; (void)pspec; (void)user_data;
    sync_all_wb_uis();
}

static void on_ref_scale_destroyed(GtkWidget *w, gpointer user_data) {
    (void)user_data;
    for (int i = 0; i < g_wb_ui_count; i++) {
        if (g_wb_uis[i].ref_scale == w) {
            g_wb_uis[i].ref_scale = NULL;
        }
    }
}

static void on_wb_ui_destroyed(GtkWidget *w, gpointer user_data) {
    (void)user_data;
    for (int i = 0; i < g_wb_ui_count; i++) {
        if (g_wb_uis[i].root_box == w) {
            memset(&g_wb_uis[i], 0, sizeof(g_wb_uis[i]));
        }
    }
}

static GtkWidget *find_label_in_box(GtkWidget *box, const char *prefix) {
    if (!widget_is_a(box, g_ui.gtk_container_get_type())) return NULL;
    size_t plen = strlen(prefix);
    GList *children = g_ui.gtk_container_get_children((GtkContainer *)box);
    GtkWidget *found = NULL;
    for (GList *l = children; l && !found; l = l->next) {
        GtkWidget *c = (GtkWidget *)l->data;
        if (widget_is_a(c, g_ui.gtk_label_get_type())) {
            const char *t = g_ui.gtk_label_get_text((GtkLabel *)c);
            if (t && strncmp(t, prefix, plen) == 0) found = c;
        } else if (widget_is_a(c, g_ui.gtk_container_get_type())) {
            found = find_label_in_box(c, prefix);
        }
    }
    g_ui.g_list_free(children);
    return found;
}

static GtkWidget *find_button_in_box(GtkWidget *box) {
    if (!widget_is_a(box, g_ui.gtk_container_get_type())) return NULL;
    GList *children = g_ui.gtk_container_get_children((GtkContainer *)box);
    GtkWidget *found = NULL;
    for (GList *l = children; l && !found; l = l->next) {
        GtkWidget *c = (GtkWidget *)l->data;
        if (widget_is_a(c, g_ui.gtk_button_get_type())) {
            found = c;
        }
    }
    g_ui.g_list_free(children);
    return found;
}

static GtkWidget *find_range_in_box(GtkWidget *box) {
    if (!widget_is_a(box, g_ui.gtk_container_get_type())) return NULL;
    GList *children = g_ui.gtk_container_get_children((GtkContainer *)box);
    GtkWidget *found = NULL;
    for (GList *l = children; l && !found; l = l->next) {
        GtkWidget *c = (GtkWidget *)l->data;
        if (widget_is_a(c, g_ui.gtk_range_get_type())) {
            found = c;
        }
    }
    g_ui.g_list_free(children);
    return found;
}

static int find_child_index(GtkWidget *container, GtkWidget *target) {
    if (!widget_is_a(container, g_ui.gtk_container_get_type())) return -1;
    GList *children = g_ui.gtk_container_get_children((GtkContainer *)container);
    int idx = 0, found = -1;
    for (GList *l = children; l; l = l->next, idx++) {
        if ((GtkWidget *)l->data == target) {
            found = idx;
            break;
        }
    }
    g_ui.g_list_free(children);
    return found;
}

static GtkWidget *find_ancestor_scrolled_window(GtkWidget *w) {
    GtkWidget *cur = w;
    for (int depth = 0; cur && depth < 16; depth++) {
        if (widget_is_a(cur, g_ui.gtk_scrolled_window_get_type())) {
            return cur;
        }
        cur = g_ui.gtk_widget_get_parent(cur);
    }
    return NULL;
}

static void sync_main_window_heights(void) {
    int wb_on = atomic_load_explicit(&g_wb_enabled, memory_order_relaxed);
    int base_h = 800 + (wb_on ? 112 : 0);

    /* If the Passthrough scrolled window still reports vertical overflow while WB controls are visible, grow to remove the scrollbar. */
    if (wb_on && !g_win_height_capped) {
        for (int i = 0; i < g_wb_ui_count; i++) {
            GtkWidget *sw = g_wb_uis[i].scrolled_win;
            if (!sw || !g_ui.gtk_widget_get_mapped(sw)) continue;
            GtkAdjustment *adj = g_ui.gtk_scrolled_window_get_vadjustment((GtkScrolledWindow *)sw);
            if (!adj) continue;
            double upper = g_ui.gtk_adjustment_get_upper(adj);
            double page = g_ui.gtk_adjustment_get_page_size(adj);
            if (page > 100.0 && upper > page + 2.0) {
                int extra = (int)ceil(upper - page) + 6;
                if (extra > 0) {
                    int cand = g_extra_overflow_h + extra;
                    if (cand > 160) cand = 160;
                    if (cand > g_extra_overflow_h) g_extra_overflow_h = cand;
                }
            }
        }
    }

    int target_h = base_h + (wb_on ? g_extra_overflow_h : 0);
    if (target_h > 1120) target_h = 1120;

    GList *tops = g_ui.gtk_window_list_toplevels();
    for (GList *l = tops; l; l = l->next) {
        GtkWidget *win = (GtkWidget *)l->data;
        if (!widget_is_a(win, g_ui.gtk_window_get_type())) continue;
        int is_main = g_ui.g_object_get_data(win, "cornice-main-win") != NULL;
        if (!is_main) {
            gint req_w = -1, req_h = -1, def_w = -1, def_h = -1;
            g_ui.gtk_widget_get_size_request(win, &req_w, &req_h);
            g_ui.gtk_window_get_default_size((GtkWindow *)win, &def_w, &def_h);
            int alloc_w = g_ui.gtk_widget_get_allocated_width(win);
            if (req_w == 1422 || def_w == 1422 || alloc_w == 1422) {
                g_ui.g_object_set_data(win, "cornice-main-win", (gpointer)1);
                is_main = 1;
            }
        }
        if (!is_main) continue;

        int alloc_h = g_ui.gtk_widget_get_allocated_height(win);
        if (wb_on && g_last_win_height > 800 && alloc_h > 100 && alloc_h < g_last_win_height - 4) {
            g_win_height_capped = 1;
        }

        gint cur_w = -1, cur_h = -1;
        g_ui.gtk_widget_get_size_request(win, &cur_w, &cur_h);
        if (cur_w != 1422 || cur_h != target_h || g_last_win_height != target_h) {
            g_ui.gtk_widget_set_size_request(win, 1422, target_h);
            g_ui.gtk_window_resize((GtkWindow *)win, 1422, target_h);
        }
    }
    g_ui.g_list_free(tops);
    g_last_win_height = target_h;
}

static void inject_white_balance_controls(GtkWidget *vf_label) {
    GtkWidget *vf_row = g_ui.gtk_widget_get_parent(vf_label);
    if (!vf_row) return;
    GtkWidget *card_box = g_ui.gtk_widget_get_parent(vf_row);
    if (!card_box || !widget_is_a(card_box, g_ui.gtk_box_get_type())) return;
    if (g_ui.g_object_get_data(card_box, "cornice-wb-injected")) return;

    int slot = -1;
    for (int i = 0; i < g_wb_ui_count; i++) {
        if (!g_wb_uis[i].root_box) {
            slot = i;
            break;
        }
    }
    if (slot < 0) {
        if (g_wb_ui_count >= MAX_UI_INSTANCES) return;
        slot = g_wb_ui_count++;
    }

    g_ui.g_object_set_data(card_box, "cornice-wb-injected", (gpointer)1);

    gint card_spacing = g_ui.gtk_box_get_spacing((GtkBox *)card_box);
    if (card_spacing <= 0) card_spacing = 12;

    GtkWidget *root_box = g_ui.gtk_box_new(GTK_ORIENTATION_VERTICAL, card_spacing);
    g_ui.gtk_widget_set_no_show_all(root_box, 1);

    /* Row 1: matches native "Noise filtering" row (12px row spacing, 4px button group spacing) */
    GtkWidget *mode_row = g_ui.gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 12);
    GtkWidget *mode_title = g_ui.gtk_label_new("White balance");
    g_ui.gtk_label_set_xalign((GtkLabel *)mode_title, 0.0f);
    g_ui.gtk_style_context_add_class(g_ui.gtk_widget_get_style_context(mode_title), "passthrough-title");
    g_ui.gtk_box_pack_start((GtkBox *)mode_row, mode_title, 0, 0, 0);

    GtkWidget *btn_box = g_ui.gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 4);
    GtkWidget *btn_auto = g_ui.gtk_button_new_with_label("Auto");
    GtkWidget *btn_tamed = g_ui.gtk_button_new_with_label("Tamed");
    GtkWidget *btn_manual = g_ui.gtk_button_new_with_label("Manual");
    g_ui.gtk_box_pack_start((GtkBox *)btn_box, btn_auto, 0, 0, 0);
    g_ui.gtk_box_pack_start((GtkBox *)btn_box, btn_tamed, 0, 0, 0);
    g_ui.gtk_box_pack_start((GtkBox *)btn_box, btn_manual, 0, 0, 0);
    g_ui.gtk_box_pack_end((GtkBox *)mode_row, btn_box, 0, 0, 0);

    /* Row 2: matches native "Brightness (EV)" / "Vertical framing (°)" slider row pixel-for-pixel */
    GtkWidget *temp_row = g_ui.gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 12);
    GtkWidget *temp_title = g_ui.gtk_label_new("Temperature (K)");
    g_ui.gtk_label_set_xalign((GtkLabel *)temp_title, 0.0f);
    g_ui.gtk_style_context_add_class(g_ui.gtk_widget_get_style_context(temp_title), "passthrough-title");

    /* Align Temperature label and Lock/Reset button columns cleanly with Brightness & Vertical framing */
    GtkWidget *br_label = find_label_in_box(card_box, "Brightness (EV)");
    GtkSizeGroup *sg = g_ui.gtk_size_group_new(GTK_SIZE_GROUP_HORIZONTAL);
    if (sg) {
        g_ui.gtk_size_group_add_widget(sg, vf_label);
        if (br_label) g_ui.gtk_size_group_add_widget(sg, br_label);
        g_ui.gtk_size_group_add_widget(sg, temp_title);
        g_ui.g_object_unref(sg);
    }

    GtkWidget *br_row = br_label ? g_ui.gtk_widget_get_parent(br_label) : NULL;
    GtkWidget *ref_scale = br_row ? find_range_in_box(br_row) : NULL;
    if (!ref_scale) {
        ref_scale = find_range_in_box(vf_row);
    }

    GtkWidget *action_btn = g_ui.gtk_button_new_with_label("Lock");
    GtkSizeGroup *btn_sg = g_ui.gtk_size_group_new(GTK_SIZE_GROUP_HORIZONTAL);
    if (btn_sg) {
        GtkWidget *vf_btn = find_button_in_box(vf_row);
        if (vf_btn) g_ui.gtk_size_group_add_widget(btn_sg, vf_btn);
        GtkWidget *br_btn = br_row ? find_button_in_box(br_row) : NULL;
        if (br_btn) g_ui.gtk_size_group_add_widget(btn_sg, br_btn);
        g_ui.gtk_size_group_add_widget(btn_sg, action_btn);
        g_ui.g_object_unref(btn_sg);
    }

    GtkWidget *scale = g_ui.gtk_scale_new_with_range(
        GTK_ORIENTATION_HORIZONTAL,
        (double)ARCTURUS_WB_MIN_K,
        (double)ARCTURUS_WB_MAX_K,
        (double)ARCTURUS_WB_STEP_K
    );
    g_ui.gtk_scale_set_digits((GtkScale *)scale, 0);
    g_ui.gtk_scale_set_value_pos((GtkScale *)scale, GTK_POS_RIGHT);
    g_ui.gtk_widget_set_hexpand(scale, 1);

    g_ui.gtk_box_pack_start((GtkBox *)temp_row, temp_title, 0, 0, 0);
    g_ui.gtk_box_pack_start((GtkBox *)temp_row, action_btn, 0, 0, 0);
    g_ui.gtk_box_pack_start((GtkBox *)temp_row, scale, 1, 1, 0);

    g_ui.gtk_box_pack_start((GtkBox *)root_box, temp_row, 0, 1, 0);
    g_ui.gtk_box_pack_start((GtkBox *)root_box, mode_row, 0, 1, 0);
    g_ui.gtk_box_pack_start((GtkBox *)card_box, root_box, 0, 1, 0);

    int vf_idx = find_child_index(card_box, vf_row);
    if (vf_idx >= 0) {
        g_ui.gtk_box_reorder_child((GtkBox *)card_box, root_box, vf_idx + 1);
    }

    g_ui.gtk_widget_show(mode_row);
    g_ui.gtk_widget_show(mode_title);
    g_ui.gtk_widget_show(btn_box);
    g_ui.gtk_widget_show(btn_auto);
    g_ui.gtk_widget_show(btn_tamed);
    g_ui.gtk_widget_show(btn_manual);
    g_ui.gtk_widget_show(temp_row);
    g_ui.gtk_widget_show(temp_title);
    g_ui.gtk_widget_show(action_btn);
    g_ui.gtk_widget_show(scale);

    g_ui.g_signal_connect_data(btn_auto, "clicked", (GCallback)on_wb_auto_clicked, NULL, NULL, 0);
    g_ui.g_signal_connect_data(btn_tamed, "clicked", (GCallback)on_wb_tamed_clicked, NULL, NULL, 0);
    g_ui.g_signal_connect_data(btn_manual, "clicked", (GCallback)on_wb_manual_clicked, NULL, NULL, 0);
    g_ui.g_signal_connect_data(action_btn, "clicked", (GCallback)on_wb_action_clicked, NULL, NULL, 0);
    g_ui.g_signal_connect_data(scale, "value-changed", (GCallback)on_wb_kelvin_changed, NULL, NULL, 0);
    g_ui.g_signal_connect_data(root_box, "destroy", (GCallback)on_wb_ui_destroyed, NULL, NULL, 0);

    if (ref_scale) {
        g_ui.g_signal_connect_data(ref_scale, "notify::sensitive", (GCallback)on_ref_sensitive_changed, NULL, NULL, 0);
        g_ui.g_signal_connect_data(ref_scale, "destroy", (GCallback)on_ref_scale_destroyed, NULL, NULL, 0);
    }

    wb_ui_instance_t *ui = &g_wb_uis[slot];
    ui->root_box = root_box;
    ui->ref_scale = ref_scale;
    ui->scrolled_win = find_ancestor_scrolled_window(card_box);
    ui->btn_auto = btn_auto;
    ui->btn_tamed = btn_tamed;
    ui->btn_manual = btn_manual;
    ui->action_btn = action_btn;
    ui->scale = scale;

    sync_all_wb_uis();
    sync_main_window_heights();
    fprintf(stderr, "[cornice-arcturus] injected Passthrough white balance controls\n");
}

/* ---- Feature 2: VR Notification Overlay Size Slider ---- */

static void apply_notification_overlay_size(void) {
    int enabled = atomic_load_explicit(&g_notif_size_enabled, memory_order_relaxed);
    int pct = atomic_load_explicit(&g_notif_size_pct, memory_order_relaxed);
    int is_default = (!enabled || pct == ARCTURUS_NOTIF_DEFAULT_PCT);
    if (is_default && !g_notif_width_dirty) return;

    void *dl_handle = NULL;
    vr_get_generic_interface_fn_t get_iface =
        (vr_get_generic_interface_fn_t)dlsym(RTLD_DEFAULT, "VR_GetGenericInterface");
    if (!get_iface) {
        dl_handle = dlopen(OPENVR_LIB_PATH, RTLD_LAZY | RTLD_NOLOAD);
        if (!dl_handle) dl_handle = dlopen("libopenvr_api.so", RTLD_LAZY | RTLD_NOLOAD);
        if (dl_handle) get_iface = (vr_get_generic_interface_fn_t)dlsym(dl_handle, "VR_GetGenericInterface");
    }
    if (!get_iface) goto done;

    int vr_err = 0;
    void *ov = get_iface("IVROverlay_028", &vr_err);
    if (!ov || vr_err != 0) goto done;

    void **vtable = *(void ***)ov;
    if (!vtable || !vtable[0] || !vtable[22] || !vtable[23]) goto done;

    vr_find_overlay_fn_t find_overlay = (vr_find_overlay_fn_t)vtable[0];
    vr_set_width_fn_t set_width = (vr_set_width_fn_t)vtable[22];
    vr_get_width_fn_t get_width = (vr_get_width_fn_t)vtable[23];

    float target_w = arcturus_notif_width_meters(pct, enabled);
    const char *keys[2] = { NOTIF_OVERLAY_KEY_0, NOTIF_OVERLAY_KEY_1 };
    int found_any = 0;
    int all_found_restored = 1;

    for (int i = 0; i < 2; i++) {
        uint64_t handle = 0;
        if (find_overlay(ov, keys[i], &handle) != 0 || handle == 0) {
            continue;
        }
        found_any = 1;
        float cur_w = 0.0f;
        int got = (get_width(ov, handle, &cur_w) == 0);
        if (!got || fabsf(cur_w - target_w) > 0.002f) {
            if (set_width(ov, handle, target_w) != 0) {
                all_found_restored = 0;
            }
        }
    }

    if (is_default && found_any && all_found_restored) {
        g_notif_width_dirty = 0;
    } else if (!is_default) {
        g_notif_width_dirty = 1;
    }

done:
    if (dl_handle) {
        dlclose(dl_handle);
    }
}

static void sync_all_notif_uis(void) {
    int enabled = atomic_load_explicit(&g_notif_size_enabled, memory_order_relaxed);
    int pct = arcturus_round_notif_pct((double)atomic_load_explicit(&g_notif_size_pct, memory_order_relaxed));

    g_syncing_notif = 1;
    for (int i = 0; i < g_notif_ui_count; i++) {
        notif_ui_instance_t *ui = &g_notif_uis[i];
        if (!ui->root_box) continue;
        g_ui.gtk_widget_set_visible(ui->root_box, enabled ? 1 : 0);
        if (ui->reset_btn) {
            g_ui.gtk_widget_set_sensitive(ui->reset_btn, pct != ARCTURUS_NOTIF_DEFAULT_PCT ? 1 : 0);
        }
        if (ui->scale) {
            double cur = g_ui.gtk_range_get_value((GtkRange *)ui->scale);
            if (fabs(cur - (double)pct) >= 2.5) {
                g_ui.gtk_range_set_value((GtkRange *)ui->scale, (double)pct);
            }
        }
    }
    g_syncing_notif = 0;
}

static void on_notif_reset_clicked(GtkWidget *btn, gpointer user_data) {
    (void)btn; (void)user_data;
    atomic_store_explicit(&g_notif_size_pct, ARCTURUS_NOTIF_DEFAULT_PCT, memory_order_relaxed);
    g_notif_width_dirty = 1;
    save_config();
    sync_all_notif_uis();
    apply_notification_overlay_size();
}

static void on_notif_size_changed(GtkRange *range, gpointer user_data) {
    (void)user_data;
    if (g_syncing_notif) return;
    int pct = arcturus_round_notif_pct(g_ui.gtk_range_get_value(range));
    int prev_pct = atomic_load_explicit(&g_notif_size_pct, memory_order_relaxed);
    if (pct == prev_pct) return;
    atomic_store_explicit(&g_notif_size_pct, pct, memory_order_relaxed);
    g_notif_width_dirty = 1;
    save_config();
    sync_all_notif_uis();
    apply_notification_overlay_size();
}

static void on_notif_ui_destroyed(GtkWidget *w, gpointer user_data) {
    (void)user_data;
    for (int i = 0; i < g_notif_ui_count; i++) {
        if (g_notif_uis[i].root_box == w) {
            memset(&g_notif_uis[i], 0, sizeof(g_notif_uis[i]));
        }
    }
}

static void inject_notification_size_control(GtkWidget *anv_label) {
    GtkWidget *anv_row = g_ui.gtk_widget_get_parent(anv_label);
    if (!anv_row) return;
    GtkWidget *card_box = g_ui.gtk_widget_get_parent(anv_row);
    if (!card_box || !widget_is_a(card_box, g_ui.gtk_box_get_type())) return;
    if (g_ui.g_object_get_data(card_box, "cornice-notif-size-injected")) return;

    int slot = -1;
    for (int i = 0; i < g_notif_ui_count; i++) {
        if (!g_notif_uis[i].root_box) {
            slot = i;
            break;
        }
    }
    if (slot < 0) {
        if (g_notif_ui_count >= MAX_UI_INSTANCES) return;
        slot = g_notif_ui_count++;
    }

    g_ui.g_object_set_data(card_box, "cornice-notif-size-injected", (gpointer)1);

    GtkWidget *root_box = g_ui.gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 12);
    g_ui.gtk_widget_set_margin_top(root_box, 8);
    g_ui.gtk_widget_set_no_show_all(root_box, 1);

    GtkWidget *title = g_ui.gtk_label_new("Notification size (%)");
    g_ui.gtk_label_set_xalign((GtkLabel *)title, 0.0f);
    g_ui.gtk_style_context_add_class(g_ui.gtk_widget_get_style_context(title), "heading");

    GtkWidget *reset_btn = g_ui.gtk_button_new_with_label("Reset");
    g_ui.gtk_widget_set_valign(reset_btn, GTK_ALIGN_CENTER);

    GtkWidget *scale = g_ui.gtk_scale_new_with_range(
        GTK_ORIENTATION_HORIZONTAL,
        (double)ARCTURUS_NOTIF_MIN_PCT,
        (double)ARCTURUS_NOTIF_MAX_PCT,
        (double)ARCTURUS_NOTIF_STEP_PCT
    );
    g_ui.gtk_scale_set_digits((GtkScale *)scale, 0);
    g_ui.gtk_scale_set_value_pos((GtkScale *)scale, GTK_POS_RIGHT);
    g_ui.gtk_widget_set_hexpand(scale, 1);
    g_ui.gtk_widget_set_valign(scale, GTK_ALIGN_CENTER);

    g_ui.gtk_box_pack_start((GtkBox *)root_box, title, 0, 0, 0);
    g_ui.gtk_box_pack_start((GtkBox *)root_box, reset_btn, 0, 0, 0);
    g_ui.gtk_box_pack_start((GtkBox *)root_box, scale, 1, 1, 0);
    g_ui.gtk_box_pack_start((GtkBox *)card_box, root_box, 0, 1, 0);
    g_ui.gtk_box_reorder_child((GtkBox *)card_box, root_box, -1);

    g_ui.gtk_widget_show(title);
    g_ui.gtk_widget_show(reset_btn);
    g_ui.gtk_widget_show(scale);

    g_ui.g_signal_connect_data(reset_btn, "clicked", (GCallback)on_notif_reset_clicked, NULL, NULL, 0);
    g_ui.g_signal_connect_data(scale, "value-changed", (GCallback)on_notif_size_changed, NULL, NULL, 0);
    g_ui.g_signal_connect_data(root_box, "destroy", (GCallback)on_notif_ui_destroyed, NULL, NULL, 0);

    notif_ui_instance_t *ui = &g_notif_uis[slot];
    ui->root_box = root_box;
    ui->reset_btn = reset_btn;
    ui->scale = scale;

    sync_all_notif_uis();
    sync_main_window_heights();
    apply_notification_overlay_size();
    fprintf(stderr, "[cornice-arcturus] injected Night Vision notification size slider\n");
}

/* ---- Feature 2: Holiday Mode Live Camera LED Preview ---- */

static void draw_rounded_rect(cairo_t *cr, double x, double y, double w, double h, double r) {
    if (r > w * 0.5) r = w * 0.5;
    if (r > h * 0.5) r = h * 0.5;
    g_ui.cairo_new_sub_path(cr);
    g_ui.cairo_arc(cr, x + w - r, y + r, r, -M_PI * 0.5, 0.0);
    g_ui.cairo_arc(cr, x + w - r, y + h - r, r, 0.0, M_PI * 0.5);
    g_ui.cairo_arc(cr, x + r, y + h - r, r, M_PI * 0.5, M_PI);
    g_ui.cairo_arc(cr, x + r, y + r, r, M_PI, M_PI * 1.5);
    g_ui.cairo_close_path(cr);
}

static void draw_camera_bar_path(cairo_t *cr, double cx, double cy, double bar_w, double bar_h) {
    double r = bar_h * 0.5;
    double left_x = cx - bar_w * 0.5 + r;
    double right_x = cx + bar_w * 0.5 - r;
    double top_y = cy - r;
    double bot_y = cy + r;
    double clip_hw = bar_w * 0.13;
    double clip_h = bar_h * 0.48;
    double fillet = 5.0;

    g_ui.cairo_new_sub_path(cr);
    g_ui.cairo_move_to(cr, left_x, top_y);
    g_ui.cairo_line_to(cr, right_x, top_y);
    g_ui.cairo_arc(cr, right_x, cy, r, -M_PI * 0.5, M_PI * 0.5);
    g_ui.cairo_line_to(cr, cx + clip_hw + fillet, bot_y);
    g_ui.cairo_curve_to(cr, cx + clip_hw + 1.5, bot_y, cx + clip_hw, bot_y + 1.5, cx + clip_hw, bot_y + fillet);
    g_ui.cairo_line_to(cr, cx + clip_hw, bot_y + clip_h);
    g_ui.cairo_curve_to(
        cr,
        cx + clip_hw * 0.45,
        bot_y + clip_h - 8.0,
        cx - clip_hw * 0.45,
        bot_y + clip_h - 8.0,
        cx - clip_hw,
        bot_y + clip_h
    );
    g_ui.cairo_line_to(cr, cx - clip_hw, bot_y + fillet);
    g_ui.cairo_curve_to(cr, cx - clip_hw, bot_y + 1.5, cx - clip_hw - 1.5, bot_y, cx - clip_hw - fillet, bot_y);
    g_ui.cairo_line_to(cr, left_x, bot_y);
    g_ui.cairo_arc(cr, left_x, cy, r, M_PI * 0.5, M_PI * 1.5);
    g_ui.cairo_close_path(cr);
}

static void draw_lens(cairo_t *cr, double x, double y, double r) {
    g_ui.cairo_new_sub_path(cr);
    g_ui.cairo_arc(cr, x, y, r, 0.0, 2.0 * M_PI);
    g_ui.cairo_set_source_rgb(cr, 0.07, 0.10, 0.13);
    g_ui.cairo_fill_preserve(cr);
    g_ui.cairo_set_source_rgba(cr, 0.45, 0.58, 0.67, 0.65);
    g_ui.cairo_set_line_width(cr, 1.5);
    g_ui.cairo_stroke(cr);

    g_ui.cairo_new_sub_path(cr);
    g_ui.cairo_arc(cr, x, y, r * 0.58, 0.0, 2.0 * M_PI);
    g_ui.cairo_set_source_rgb(cr, 0.04, 0.08, 0.12);
    g_ui.cairo_fill_preserve(cr);
    g_ui.cairo_set_source_rgba(cr, 0.34, 0.87, 0.78, 0.32);
    g_ui.cairo_set_line_width(cr, 1.0);
    g_ui.cairo_stroke(cr);

    g_ui.cairo_new_sub_path(cr);
    g_ui.cairo_arc(cr, x - r * 0.22, y - r * 0.22, r * 0.16, 0.0, 2.0 * M_PI);
    g_ui.cairo_set_source_rgba(cr, 0.85, 0.95, 1.0, 0.45);
    g_ui.cairo_fill(cr);
}

static void draw_led_dot(cairo_t *cr, double x, double y, int enabled, int r8, int g8, int b8, int bri8, double env) {
    double intensity = enabled ? arcturus_clamp_d(((double)bri8 / 255.0) * env, 0.0, 1.0) : 0.0;
    double r = arcturus_clamp_d((double)r8 / 255.0, 0.0, 1.0);
    double g = arcturus_clamp_d((double)g8 / 255.0, 0.0, 1.0);
    double b = arcturus_clamp_d((double)b8 / 255.0, 0.0, 1.0);

    if (intensity > 0.02) {
        cairo_pattern_t *glow = g_ui.cairo_pattern_create_radial(x, y, 1.5, x, y, 26.0);
        g_ui.cairo_pattern_add_color_stop_rgba(glow, 0.0, r, g, b, 0.85 * intensity);
        g_ui.cairo_pattern_add_color_stop_rgba(glow, 0.35, r, g, b, 0.38 * intensity);
        g_ui.cairo_pattern_add_color_stop_rgba(glow, 1.0, r, g, b, 0.0);
        g_ui.cairo_set_source(cr, glow);
        g_ui.cairo_new_sub_path(cr);
        g_ui.cairo_arc(cr, x, y, 26.0, 0.0, 2.0 * M_PI);
        g_ui.cairo_fill(cr);
        g_ui.cairo_pattern_destroy(glow);

        g_ui.cairo_new_sub_path(cr);
        g_ui.cairo_arc(cr, x, y, 5.2, 0.0, 2.0 * M_PI);
        g_ui.cairo_set_source_rgba(cr, r, g, b, 0.35 + 0.65 * intensity);
        g_ui.cairo_fill(cr);

        g_ui.cairo_new_sub_path(cr);
        g_ui.cairo_arc(cr, x, y, 2.5, 0.0, 2.0 * M_PI);
        g_ui.cairo_set_source_rgba(
            cr,
            r + (1.0 - r) * 0.65,
            g + (1.0 - g) * 0.65,
            b + (1.0 - b) * 0.65,
            0.95 * intensity
        );
        g_ui.cairo_fill(cr);
    } else {
        g_ui.cairo_new_sub_path(cr);
        g_ui.cairo_arc(cr, x, y, 4.5, 0.0, 2.0 * M_PI);
        g_ui.cairo_set_source_rgb(cr, 0.14, 0.18, 0.22);
        g_ui.cairo_fill_preserve(cr);
        g_ui.cairo_set_source_rgba(cr, 0.35, 0.44, 0.51, 0.55);
        g_ui.cairo_set_line_width(cr, 1.0);
        g_ui.cairo_stroke(cr);
    }
}

static gboolean on_led_preview_draw(GtkWidget *area, cairo_t *cr, gpointer user_data) {
    led_preview_instance_t *inst = (led_preview_instance_t *)user_data;
    int w = g_ui.gtk_widget_get_allocated_width(area);
    int h = g_ui.gtk_widget_get_allocated_height(area);
    if (w < 40 || h < 40) return 0;

    g_ui.cairo_save(cr);

    draw_rounded_rect(cr, 1.0, 1.0, (double)w - 2.0, (double)h - 2.0, 18.0);
    g_ui.cairo_set_source_rgb(cr, 0.106, 0.137, 0.165); /* #1b232a matching .card */
    g_ui.cairo_fill_preserve(cr);
    g_ui.cairo_set_source_rgb(cr, 0.259, 0.314, 0.353); /* #42505a matching .card border */
    g_ui.cairo_set_line_width(cr, 1.0);
    g_ui.cairo_stroke(cr);

    double bar_h = arcturus_clamp_d((double)h * 0.44, 34.0, 50.0);
    double bar_w = arcturus_clamp_d((double)w * 0.62, 220.0, 310.0);
    double cx = (double)w * 0.5;
    double cy = (double)h * 0.41;

    draw_camera_bar_path(cr, cx, cy, bar_w, bar_h);
    g_ui.cairo_set_source_rgb(cr, 0.125, 0.165, 0.200);
    g_ui.cairo_fill_preserve(cr);
    g_ui.cairo_set_source_rgb(cr, 0.33, 0.42, 0.49);
    g_ui.cairo_set_line_width(cr, 1.5);
    g_ui.cairo_stroke(cr);

    double lens_r = bar_h * 0.32;
    double lens_off = bar_w * 0.5 - bar_h * 0.52;
    draw_lens(cr, cx - lens_off, cy, lens_r);
    draw_lens(cr, cx + lens_off, cy, lens_r);

    double led_off = lens_off - lens_r - 14.0;
    arcturus_led_status_t st;
    if (inst && inst->has_status) {
        st = inst->last_status;
    } else {
        memset(&st, 0, sizeof(st));
    }
    double env = st.valid ? arcturus_effect_envelope(&st, now_monotonic_ms()) : 0.0;
    draw_led_dot(
        cr,
        cx - led_off,
        cy,
        st.valid && st.powered && st.right_enable,
        st.right_r,
        st.right_g,
        st.right_b,
        st.right_brightness,
        env
    );
    draw_led_dot(
        cr,
        cx + led_off,
        cy,
        st.valid && st.powered && st.left_enable,
        st.left_r,
        st.left_g,
        st.left_b,
        st.left_brightness,
        env
    );

    g_ui.cairo_restore(cr);
    return 0;
}

static int led_status_is_animated(const arcturus_led_status_t *st) {
    return st && st->valid && st->powered &&
           (st->left_enable || st->right_enable) &&
           strcmp(st->effect, "static") != 0 &&
           strcmp(st->effect, "solid") != 0;
}

static void stop_led_preview_timer(led_preview_instance_t *inst) {
    if (inst && inst->timer_id != 0) {
        g_ui.g_source_remove(inst->timer_id);
        inst->timer_id = 0;
    }
}

static gboolean on_led_preview_tick(gpointer user_data) {
    led_preview_instance_t *inst = (led_preview_instance_t *)user_data;
    if (!inst || !inst->drawing_area || !inst->root_box) {
        return 0;
    }
    if (!atomic_load_explicit(&g_led_preview_enabled, memory_order_relaxed) ||
        !g_ui.gtk_widget_get_mapped(inst->drawing_area) ||
        !g_ui.gtk_widget_is_visible(inst->drawing_area)) {
        inst->timer_id = 0;
        return 0;
    }

    uint64_t now = now_monotonic_ms();
    int animated = inst->has_status && led_status_is_animated(&inst->last_status);
    if (animated || !inst->has_status || now - inst->last_poll_ms >= 200) {
        inst->last_poll_ms = now;
        arcturus_led_status_t cur;
        if (read_live_led_status(&cur)) {
            int changed = !inst->has_status ||
                          memcmp(&inst->last_status, &cur, sizeof(cur)) != 0;
            if (changed) {
                inst->last_status = cur;
                inst->has_status = 1;
                animated = led_status_is_animated(&inst->last_status);
                g_ui.gtk_widget_queue_draw(inst->drawing_area);
                return 1;
            }
        }
    }

    if (animated) {
        g_ui.gtk_widget_queue_draw(inst->drawing_area);
    }
    return 1;
}

static void start_led_preview_timer(led_preview_instance_t *inst) {
    if (!inst || !inst->drawing_area || !inst->root_box || inst->timer_id != 0) return;
    if (!atomic_load_explicit(&g_led_preview_enabled, memory_order_relaxed)) return;
    if (!g_ui.gtk_widget_get_mapped(inst->drawing_area) ||
        !g_ui.gtk_widget_is_visible(inst->drawing_area)) return;
    inst->timer_id = g_ui.g_timeout_add(33, on_led_preview_tick, inst);
}

static void on_preview_mapped(GtkWidget *w, gpointer user_data) {
    (void)w;
    led_preview_instance_t *inst = (led_preview_instance_t *)user_data;
    if (!inst || !inst->drawing_area) return;
    arcturus_led_status_t cur;
    if (read_live_led_status(&cur)) {
        inst->last_status = cur;
        inst->has_status = 1;
        inst->last_poll_ms = now_monotonic_ms();
        g_ui.gtk_widget_queue_draw(inst->drawing_area);
    }
    start_led_preview_timer(inst);
}

static void on_preview_unmapped(GtkWidget *w, gpointer user_data) {
    (void)w;
    stop_led_preview_timer((led_preview_instance_t *)user_data);
}

static void on_preview_destroyed(GtkWidget *w, gpointer user_data) {
    (void)user_data;
    for (int i = 0; i < g_preview_count; i++) {
        if (g_previews[i].root_box == w) {
            stop_led_preview_timer(&g_previews[i]);
            memset(&g_previews[i], 0, sizeof(g_previews[i]));
        }
    }
}

static void sync_all_previews_ui(void) {
    int enabled = atomic_load_explicit(&g_led_preview_enabled, memory_order_relaxed);
    for (int i = 0; i < g_preview_count; i++) {
        if (g_previews[i].root_box) {
            g_ui.gtk_widget_set_visible(g_previews[i].root_box, enabled ? 1 : 0);
            if (enabled) {
                start_led_preview_timer(&g_previews[i]);
            } else {
                stop_led_preview_timer(&g_previews[i]);
            }
        }
    }
}

static int subtree_has_css_class(GtkWidget *w, const char *cls, int depth) {
    if (!w || depth > 8) return 0;
    GtkStyleContext *ctx = g_ui.gtk_widget_get_style_context(w);
    if (ctx && g_ui.gtk_style_context_has_class(ctx, cls)) return 1;
    if (!widget_is_a(w, g_ui.gtk_container_get_type())) return 0;
    GList *children = g_ui.gtk_container_get_children((GtkContainer *)w);
    int found = 0;
    for (GList *l = children; l && !found; l = l->next) {
        found = subtree_has_css_class((GtkWidget *)l->data, cls, depth + 1);
    }
    g_ui.g_list_free(children);
    return found;
}

static void inject_led_preview(GtkWidget *label_widget) {
    GtkWidget *card_box = g_ui.gtk_widget_get_parent(label_widget);
    if (!card_box || !widget_is_a(card_box, g_ui.gtk_box_get_type())) return;
    if (g_ui.g_object_get_data(card_box, "cornice-led-preview-injected")) return;
    if (!subtree_has_css_class(card_box, "led-theme", 0)) return;

    int slot = -1;
    for (int i = 0; i < g_preview_count; i++) {
        if (!g_previews[i].root_box) {
            slot = i;
            break;
        }
    }
    if (slot < 0) {
        if (g_preview_count >= MAX_UI_INSTANCES) return;
        slot = g_preview_count++;
    }

    g_ui.g_object_set_data(card_box, "cornice-led-preview-injected", (gpointer)1);

    GtkWidget *root_box = g_ui.gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    g_ui.gtk_widget_set_margin_top(root_box, 8);
    g_ui.gtk_widget_set_margin_bottom(root_box, 0);
    g_ui.gtk_widget_set_no_show_all(root_box, 1);

    GtkWidget *area = g_ui.gtk_drawing_area_new();
    g_ui.gtk_widget_set_size_request(area, 380, 108);
    g_ui.gtk_widget_set_hexpand(area, 1);
    g_ui.gtk_widget_set_halign(area, GTK_ALIGN_FILL);

    GtkWidget *target_box = card_box;
    GtkWidget *page_box = g_ui.gtk_widget_get_parent(card_box);
    if (page_box && widget_is_a(page_box, g_ui.gtk_box_get_type())) {
        GtkStyleContext *pctx = g_ui.gtk_widget_get_style_context(page_box);
        if (pctx && g_ui.gtk_style_context_has_class(pctx, "settings-page")) {
            target_box = page_box;
        }
    }

    g_ui.gtk_box_pack_start((GtkBox *)root_box, area, 0, 1, 0);
    g_ui.gtk_box_pack_start((GtkBox *)target_box, root_box, 0, 1, 0);
    g_ui.gtk_box_reorder_child((GtkBox *)target_box, root_box, -1);

    g_ui.gtk_widget_show(area);

    led_preview_instance_t *inst = &g_previews[slot];
    memset(inst, 0, sizeof(*inst));
    inst->root_box = root_box;
    inst->drawing_area = area;

    g_ui.g_signal_connect_data(area, "draw", (GCallback)on_led_preview_draw, inst, NULL, 0);
    g_ui.g_signal_connect_data(area, "map", (GCallback)on_preview_mapped, inst, NULL, 0);
    g_ui.g_signal_connect_data(area, "unmap", (GCallback)on_preview_unmapped, inst, NULL, 0);
    g_ui.g_signal_connect_data(root_box, "destroy", (GCallback)on_preview_destroyed, inst, NULL, 0);

    sync_all_previews_ui();
    fprintf(stderr, "[cornice-arcturus] injected Holiday Mode live LED preview\n");
}

/* ---- Widget tree scanner ---- */

static void scan_widget_tree(GtkWidget *w, int depth) {
    if (!w || depth > 24) return;
    if (widget_is_a(w, g_ui.gtk_label_get_type())) {
        const char *txt = g_ui.gtk_label_get_text((GtkLabel *)w);
        if (txt) {
            if (strncmp(txt, "Vertical framing", 16) == 0) {
                inject_white_balance_controls(w);
            } else if (strcmp(txt, "Auto night vision") == 0) {
                inject_notification_size_control(w);
            } else if (strcmp(txt, "LEDs") == 0) {
                inject_led_preview(w);
            }
        }
        return;
    }
    if (!widget_is_a(w, g_ui.gtk_container_get_type())) return;
    GList *children = g_ui.gtk_container_get_children((GtkContainer *)w);
    for (GList *l = children; l; l = l->next) {
        scan_widget_tree((GtkWidget *)l->data, depth + 1);
    }
    g_ui.g_list_free(children);
}

static gboolean periodic_scan_and_sync(gpointer user_data) {
    (void)user_data;
    if (!ensure_ui_symbols()) return 0;

    int cfg_changed = load_config_if_changed(0);
    if (cfg_changed) {
        sync_all_previews_ui();
        sync_all_notif_uis();
    }
    /* Keep live Kelvin readout synced on Auto/Tamed sliders as AWB updates */
    if (cfg_changed || g_wb_ui_count > 0) {
        sync_all_wb_uis();
    }
    apply_notification_overlay_size();
    publish_wb_runtime_status();

    GList *tops = g_ui.gtk_window_list_toplevels();
    for (GList *l = tops; l; l = l->next) {
        scan_widget_tree((GtkWidget *)l->data, 0);
    }
    g_ui.g_list_free(tops);
    sync_main_window_heights();
    return 1;
}

static gboolean initial_ui_scan(gpointer user_data) {
    (void)periodic_scan_and_sync(user_data);
    return 0; /* G_SOURCE_REMOVE: run once on idle, then let 400ms timer take over */
}

static void schedule_ui_scan(void) {
    if (!ensure_ui_symbols()) return;
    int expected = 0;
    if (atomic_compare_exchange_strong(&g_timer_installed, &expected, 1)) {
        g_ui.g_idle_add(initial_ui_scan, NULL);
        g_ui.g_timeout_add(400, periodic_scan_and_sync, NULL);
    }
}

/* ---- Constructor & interposed symbols ---- */

static atomic_load_fn_t resolve_real_atomic_load(void) {
    atomic_load_fn_t fn = atomic_load_explicit(&g_real_atomic_load, memory_order_acquire);
    if (fn) return fn;

    fn = (atomic_load_fn_t)dlsym(RTLD_NEXT, "__atomic_load");
    if (!fn) {
        void *h = dlopen("libatomic.so.1", RTLD_LAZY | RTLD_NOLOAD);
        if (!h) h = dlopen("libatomic.so.1", RTLD_LAZY);
        if (h) fn = (atomic_load_fn_t)dlsym(h, "__atomic_load");
    }
    if (fn) {
        atomic_store_explicit(&g_real_atomic_load, fn, memory_order_release);
    }
    return fn;
}

__attribute__((constructor))
static void arcturus_ui_init(void) {
    if (is_camera_control_exe()) {
        atomic_store_explicit(&g_active, 1, memory_order_release);
        load_config_if_changed(1);
    }
}

static int is_av1_provider_caller(const void *ret_addr) {
    uintptr_t pc = (uintptr_t)ret_addr;
    if (!pc) return 0;
    if (pc == atomic_load_explicit(&g_av1_known_pc, memory_order_relaxed)) return 1;
    if (pc == atomic_load_explicit(&g_non_av1_pc, memory_order_relaxed)) return 0;

    Dl_info info;
    if (dladdr(ret_addr, &info) != 0 && info.dli_fname &&
        strstr(info.dli_fname, "libAV1ExternalCameraProvider") != NULL) {
        atomic_store_explicit(&g_av1_known_pc, pc, memory_order_relaxed);
        return 1;
    }
    atomic_store_explicit(&g_non_av1_pc, pc, memory_order_relaxed);
    return 0;
}

__attribute__((visibility("default")))
void __atomic_load(size_t size, const volatile void *ptr, void *ret, int memorder) {
    atomic_load_fn_t real_fn = resolve_real_atomic_load();
    if (real_fn) {
        real_fn(size, ptr, ret, memorder);
    } else if (ptr && ret && size > 0) {
        memcpy(ret, (const void *)(uintptr_t)ptr, size);
    }

    if (size != ARCTURUS_ISP_CFG_SIZE || !ptr || !ret ||
        !atomic_load_explicit(&g_active, memory_order_relaxed)) {
        return;
    }
    if (!is_av1_provider_caller(__builtin_return_address(0))) {
        return;
    }

    arcturus_wb_config_t wb = {0};
    wb.wb_mode = atomic_load_explicit(&g_wb_mode, memory_order_acquire);
    wb.wb_enabled = atomic_load_explicit(&g_wb_enabled, memory_order_relaxed);
    wb.led_preview_enabled = 1;
    wb.wb_kelvin = atomic_load_explicit(&g_wb_kelvin, memory_order_relaxed);
    wb.wb_tamed_min = atomic_load_explicit(&g_wb_tamed_min, memory_order_relaxed);
    wb.wb_tamed_max = atomic_load_explicit(&g_wb_tamed_max, memory_order_relaxed);

    int dirty = atomic_load_explicit(&g_wb_dirty, memory_order_relaxed);
    if (!arcturus_apply_wb_overlay((uint8_t *)ret, size, &wb, &dirty)) {
        return;
    }
    atomic_store_explicit(&g_wb_dirty, dirty, memory_order_relaxed);

    if (!wb.wb_enabled) {
        atomic_store_explicit(&g_live_cct_k, 0, memory_order_relaxed);
        return;
    }

    /* Observe live smoothed/applied CCT stored at (this + 0x52bc / 0x52c0) */
    uintptr_t base_addr = (uintptr_t)ptr;
    float *p_smooth = (float *)(base_addr - ARCTURUS_ISP_SMOOTH_DELTA);
    float *p_applied = (float *)(base_addr - ARCTURUS_ISP_APPLIED_DELTA);
    float smooth_k = *p_smooth;
    float applied_k = *p_applied;

    if (wb.wb_mode == ARCTURUS_WB_MANUAL) {
        atomic_store_explicit(&g_live_cct_k, wb.wb_kelvin, memory_order_relaxed);
        return;
    }

    if (arcturus_is_plausible_cct(smooth_k)) {
        if (wb.wb_mode == ARCTURUS_WB_TAMED) {
            float lo = (float)wb.wb_tamed_min;
            float hi = (float)wb.wb_tamed_max;
            float clamped = arcturus_clamp_f(smooth_k, lo, hi);
            int kicked = atomic_exchange_explicit(&g_wb_tamed_kick, 0, memory_order_relaxed);
            if (clamped != smooth_k) {
                *p_smooth = clamped;
                /* Allow 120 K headroom for a single 5% AWB step so we don't rewrite ISP every frame at the rails */
                if (kicked || (arcturus_is_plausible_cct(applied_k) &&
                               (applied_k < lo - 120.0f || applied_k > hi + 120.0f))) {
                    *p_applied = NAN;
                }
                smooth_k = clamped;
            } else if (kicked && arcturus_is_plausible_cct(applied_k) &&
                       (applied_k < lo || applied_k > hi)) {
                *p_applied = NAN;
            }
        }
        atomic_store_explicit(&g_live_cct_k, (int)lroundf(smooth_k), memory_order_relaxed);
    } else if (arcturus_is_plausible_cct(applied_k)) {
        atomic_store_explicit(&g_live_cct_k, (int)lroundf(applied_k), memory_order_relaxed);
    }
}

__attribute__((visibility("default")))
int g_application_run(gpointer application, int argc, char **argv) {
    if (!real_g_application_run) {
        real_g_application_run = (app_run_fn_t)dlsym(RTLD_NEXT, "g_application_run");
    }
    if (atomic_load_explicit(&g_active, memory_order_relaxed)) {
        schedule_ui_scan();
    }
    return real_g_application_run ? real_g_application_run(application, argc, argv) : 1;
}

__attribute__((visibility("default")))
void gtk_widget_show_all(GtkWidget *widget) {
    if (!real_gtk_widget_show_all) {
        real_gtk_widget_show_all = (show_all_fn_t)dlsym(RTLD_NEXT, "gtk_widget_show_all");
    }
    if (real_gtk_widget_show_all) {
        real_gtk_widget_show_all(widget);
    }
    if (atomic_load_explicit(&g_active, memory_order_relaxed) && widget && ensure_ui_symbols()) {
        scan_widget_tree(widget, 0);
        schedule_ui_scan();
    }
}
