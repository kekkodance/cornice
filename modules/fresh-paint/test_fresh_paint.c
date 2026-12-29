#include <assert.h>
#include <stdio.h>

#include <embedded_assets.h>
#include "fresh_paint_logic.h"

int main(void) {
    /* Only exact SteamVR VR Overlay settings CSS/JS suffixes match. */
    assert(fresh_paint_match_kind("/opt/steamvr/resources/webinterface/dashboard/css/systemui.css") ==
           FRESH_PAINT_KIND_CSS);
    assert(fresh_paint_match_kind("/opt/steamvr/resources/webinterface/dashboard/systemui.js") ==
           FRESH_PAINT_KIND_JS);

    /* Desktop settings and unrelated SteamVR/SteamOS files must never match. */
    assert(fresh_paint_match_kind("/opt/steamvr/resources/webinterface/dashboard/css/settings_desktop.css") ==
           FRESH_PAINT_KIND_NONE);
    assert(fresh_paint_match_kind("/opt/steamvr/resources/webinterface/dashboard/settings_desktop.js") ==
           FRESH_PAINT_KIND_NONE);
    assert(fresh_paint_match_kind(NULL) == FRESH_PAINT_KIND_NONE);
    assert(fresh_paint_match_kind("") == FRESH_PAINT_KIND_NONE);
    assert(fresh_paint_match_kind("/opt/steamvr/resources/webinterface/dashboard/css/systemui.css.bak") ==
           FRESH_PAINT_KIND_NONE);
    assert(fresh_paint_match_kind("/opt/steamvr/resources/webinterface/dashboard/systemui.html") ==
           FRESH_PAINT_KIND_NONE);
    assert(fresh_paint_match_kind("/opt/steamvr/resources/webinterface/dashboard/chunk~8012d0c89.js") ==
           FRESH_PAINT_KIND_NONE);
    assert(fresh_paint_match_kind("/home/steamos/.local/share/Steam/steamui/css/sp.css") ==
           FRESH_PAINT_KIND_NONE);

    /* Read-only fopen mode check must reject read-write ("r+") and write modes. */
    assert(fresh_paint_is_readonly_mode("r"));
    assert(fresh_paint_is_readonly_mode("rb"));
    assert(fresh_paint_is_readonly_mode("re"));
    assert(!fresh_paint_is_readonly_mode("r+"));
    assert(!fresh_paint_is_readonly_mode("rb+"));
    assert(!fresh_paint_is_readonly_mode("r+b"));
    assert(!fresh_paint_is_readonly_mode("w"));
    assert(!fresh_paint_is_readonly_mode("a"));
    assert(!fresh_paint_is_readonly_mode(NULL));

    /* Stat patching adjusts size by (1 + extra_len) and keeps mtime past-bounded & distinct. */
    off_t sz = 1000;
    time_t mt = 1700000000;
    assert(fresh_paint_patch_stat_values(&sz, &mt, 500, 0x12345678u));
    assert(sz == 1501);
    assert(mt > 0 && mt < 1700000000);

    off_t sz2 = 1000;
    time_t mt2 = 1700000000;
    assert(fresh_paint_patch_stat_values(&sz2, &mt2, 500, 0x12345679u));
    assert(sz2 == 1501);
    assert(mt2 > 0 && mt2 < 1700000000 && mt2 != mt);

    /* Edge case: tiny orig_mtime stays positive and changes. */
    off_t sz3 = 100;
    time_t mt3 = 0;
    assert(fresh_paint_patch_stat_values(&sz3, &mt3, 100, 0xdeadbeefu));
    assert(mt3 > 0);

    /* Reject invalid sizes / bounds (including > 16 MiB orig file). */
    off_t bad_sz = 1000;
    time_t bad_mt = 1700000000;
    assert(!fresh_paint_patch_stat_values(&bad_sz, &bad_mt, 0, 1u));
    assert(!fresh_paint_patch_stat_values(&bad_sz, &bad_mt, FRESH_PAINT_MAX_APPEND_BYTES + 1u, 1u));
    off_t huge_sz = (off_t)(FRESH_PAINT_MAX_ORIG_BYTES + 1u);
    assert(!fresh_paint_patch_stat_values(&huge_sz, &bad_mt, 100u, 1u));
    off_t neg_sz = -1;
    assert(!fresh_paint_patch_stat_values(&neg_sz, &bad_mt, 100u, 1u));

    /* Embedded CSS and JS payloads must be non-empty and within append cap. */
    assert(k_fresh_paint_css_len > 1000u && k_fresh_paint_css_len <= FRESH_PAINT_MAX_APPEND_BYTES);
    assert(k_fresh_paint_js_len > 500u && k_fresh_paint_js_len <= FRESH_PAINT_MAX_APPEND_BYTES);
    assert(k_fresh_paint_css_tag != 0u);
    assert(k_fresh_paint_js_tag != 0u);

    printf("test_fresh_paint: all assertions passed (css=%zu bytes, js=%zu bytes)\n",
           k_fresh_paint_css_len, k_fresh_paint_js_len);
    return 0;
}
