#include "arcturus_math.h"
#include <assert.h>
#include <math.h>
#include <stdio.h>
#include <string.h>

static void test_wb_config_and_overlay(void) {
    arcturus_wb_config_t cfg;
    arcturus_parse_wb_config(
        "wb_enabled=1\nled_preview_enabled=0\nwb_mode=manual\nwb_kelvin=4230\n"
        "wb_tamed_min=3400\nwb_tamed_max=5600\nnotif_size_enabled=1\nnotif_size_pct=53\n",
        &cfg
    );
    assert(cfg.wb_enabled == 1);
    assert(cfg.led_preview_enabled == 0);
    assert(cfg.wb_mode == ARCTURUS_WB_MANUAL);
    assert(cfg.wb_kelvin == 4250); /* rounded to nearest 50K step */
    assert(cfg.wb_tamed_min == 3400);
    assert(cfg.wb_tamed_max == 5600);
    assert(cfg.notif_size_enabled == 1);
    assert(cfg.notif_size_pct == 55); /* rounded to nearest 5% step */
    assert(fabsf(arcturus_notif_width_meters(100, 1) - 0.55f) < 1e-5f);
    assert(fabsf(arcturus_notif_width_meters(50, 1) - 0.275f) < 1e-5f);
    assert(fabsf(arcturus_notif_width_meters(50, 0) - 0.55f) < 1e-5f);
    assert(arcturus_round_notif_pct(5) == 20);
    assert(arcturus_round_notif_pct(250) == 120);

    /* Invalid range falls back safely to defaults */
    arcturus_parse_wb_config("wb_mode=tamed\nwb_tamed_min=6000\nwb_tamed_max=3000\n", &cfg);
    assert(cfg.wb_mode == ARCTURUS_WB_TAMED);
    assert(cfg.wb_tamed_min == ARCTURUS_WB_TAMED_MIN_K);
    assert(cfg.wb_tamed_max == ARCTURUS_WB_TAMED_MAX_K);

    /* Simulate 92-byte ISP config struct */
    uint8_t isp[ARCTURUS_ISP_CFG_SIZE];
    memset(isp, 0, sizeof(isp));
    isp[ARCTURUS_ISP_OFF_WB_EN] = 1;
    isp[ARCTURUS_ISP_OFF_AUTO_WB] = 1;
    isp[ARCTURUS_ISP_OFF_AWB_LOCKED] = 0;

    int dirty = 0;
    /* Manual mode writes manual_cct and flips use_auto_wb = 0 */
    arcturus_wb_config_default(&cfg);
    cfg.wb_mode = ARCTURUS_WB_MANUAL;
    cfg.wb_kelvin = 4800;
    assert(arcturus_apply_wb_overlay(isp, sizeof(isp), &cfg, &dirty) == 1);
    assert(dirty == 1);
    assert(isp[ARCTURUS_ISP_OFF_AUTO_WB] == 0);
    float applied_k = 0.0f;
    memcpy(&applied_k, isp + ARCTURUS_ISP_OFF_MANUAL_K, sizeof(float));
    assert(fabsf(applied_k - 4800.0f) < 0.01f);

    /* Returning to Auto flips use_auto_wb back to 1 */
    cfg.wb_mode = ARCTURUS_WB_AUTO;
    assert(arcturus_apply_wb_overlay(isp, sizeof(isp), &cfg, &dirty) == 1);
    assert(isp[ARCTURUS_ISP_OFF_AUTO_WB] == 1);
    assert(isp[ARCTURUS_ISP_OFF_AWB_LOCKED] == 0);

    /* Next load sees raw auto=1 and clears dirty flag */
    assert(arcturus_apply_wb_overlay(isp, sizeof(isp), &cfg, &dirty) == 1);
    assert(dirty == 0);

    /* Reject garbage bytes that don't look like a valid ISP config */
    isp[ARCTURUS_ISP_OFF_AUTO_WB] = 99;
    assert(arcturus_apply_wb_overlay(isp, sizeof(isp), &cfg, &dirty) == 0);
}

static void test_led_status_parser(void) {
    const char *sample =
        "present=1 powered=1 effect=static left_enable=1 left_rgb=0 70 255 "
        "left_brightness=160 right_enable=1 right_rgb=255 32 16 right_brightness=200 "
        "timing_ms=630 315 630 315 last_error=0 override=0\n";
    arcturus_led_status_t st;
    assert(arcturus_parse_led_status(sample, &st) == 1);
    assert(st.present == 1 && st.powered == 1);
    assert(strcmp(st.effect, "static") == 0);
    assert(st.left_enable == 1 && st.left_r == 0 && st.left_g == 70 && st.left_b == 255 && st.left_brightness == 160);
    assert(st.right_enable == 1 && st.right_r == 255 && st.right_g == 32 && st.right_b == 16 && st.right_brightness == 200);
    assert(st.timing_ms[0] == 630 && st.timing_ms[1] == 315);
    assert(fabs(arcturus_effect_envelope(&st, 12345) - 1.0) < 1e-6);

    const char *breathe =
        "present=1 powered=1 effect=breathe left_enable=1 left_rgb=255 0 0 "
        "left_brightness=255 right_enable=1 right_rgb=0 255 0 right_brightness=255 "
        "timing_ms=1000 500 1000 500\n";
    assert(arcturus_parse_led_status(breathe, &st) == 1);
    assert(fabs(arcturus_effect_envelope(&st, 0) - 0.0) < 1e-6);
    assert(fabs(arcturus_effect_envelope(&st, 500) - 0.5) < 1e-6);
    assert(fabs(arcturus_effect_envelope(&st, 1250) - 1.0) < 1e-6);
    assert(fabs(arcturus_effect_envelope(&st, 2000) - 0.5) < 1e-6);
    assert(fabs(arcturus_effect_envelope(&st, 2750) - 0.0) < 1e-6);
}

int main(void) {
    test_wb_config_and_overlay();
    test_led_status_parser();
    printf("arcturus_tweaks tests OK\n");
    return 0;
}
