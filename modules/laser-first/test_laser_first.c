/*
 * Unit test for cornice-laser-first using an in-process mock libopenvr_api.so.
 *
 * Build & run:
 *   gcc -std=gnu11 -O1 -Wall -Wextra -Werror -fPIC -shared -DMOCK_OPENVR \
 *       -o "$tmp/libmock_openvr.so" modules/laser-first/test_laser_first.c
 *   gcc -std=gnu11 -O1 -Wall -Wextra -Werror -o "$tmp/cornice-laser-first" \
 *       modules/laser-first/laser_first.c -ldl
 *   gcc -std=gnu11 -O1 -Wall -Wextra -Werror -o "$tmp/test_laser_first" \
 *       modules/laser-first/test_laser_first.c
 *   "$tmp/test_laser_first" "$tmp/cornice-laser-first" "$tmp/libmock_openvr.so"
 */
#define _GNU_SOURCE
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef MOCK_OPENVR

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

static const char *state_file(void) {
    const char *p = getenv("MOCK_OPENVR_STATE");
    return p ? p : "/tmp/mock_openvr_state";
}

static bool read_state(void) {
    FILE *fp = fopen(state_file(), "rb");
    if (!fp) return true; /* Steam Frame stock default: preferGamepadMode = true */
    char buf[32] = {0};
    size_t n = fread(buf, 1, sizeof(buf) - 1, fp);
    fclose(fp);
    (void)n;
    return strncmp(buf, "false", 5) != 0;
}

static void write_state(const char *val) {
    FILE *fp = fopen(state_file(), "wb");
    if (!fp) return;
    fputs(val, fp);
    fclose(fp);
}

static char *mock_err_name(int e) {
    return e == 0 ? (char *)"VRSettingsError_None" : (char *)"VRSettingsError_WriteFailed";
}

static void mock_set_bool(char *sec, char *key, bool val, int *err) {
    if (getenv("MOCK_OPENVR_WRITE_FAIL")) {
        if (err) *err = 2;
        return;
    }
    assert(strcmp(sec, "dashboard") == 0);
    assert(strcmp(key, "preferGamepadMode") == 0);
    write_state(val ? "true\n" : "false\n");
    if (err) *err = 0;
}

static bool mock_get_bool(char *sec, char *key, int *err) {
    assert(strcmp(sec, "dashboard") == 0);
    assert(strcmp(key, "preferGamepadMode") == 0);
    FILE *fp = fopen(state_file(), "rb");
    if (!fp && getenv("MOCK_OPENVR_NO_DEFAULT")) {
        if (err) *err = 5;
        return false;
    }
    if (fp) fclose(fp);
    if (err) *err = 0;
    return read_state();
}

static void mock_remove_key(char *sec, char *key, int *err) {
    assert(strcmp(sec, "dashboard") == 0);
    assert(strcmp(key, "preferGamepadMode") == 0);
    remove(state_file());
    if (err) *err = 0;
}

static struct VR_IVRSettings_FnTable g_table = {
    .GetSettingsErrorNameFromEnum = mock_err_name,
    .SetBool = mock_set_bool,
    .GetBool = mock_get_bool,
    .RemoveKeyInSection = mock_remove_key,
};

intptr_t VR_InitInternal(int *peError, int eType) {
    assert(eType == 3);
    if (getenv("MOCK_OPENVR_OFFLINE")) {
        if (peError) *peError = 121;
        return 0;
    }
    if (peError) *peError = 0;
    return 1;
}

void VR_ShutdownInternal(void) {}

intptr_t VR_GetGenericInterface(const char *ver, int *peError) {
    if (strcmp(ver, "FnTable:IVRSettings_003") == 0) {
        if (peError) *peError = 0;
        return (intptr_t)&g_table;
    }
    if (peError) *peError = 105;
    return 0;
}

#else

#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

static int run_helper(const char *bin, const char *arg1, const char *arg2, char *out, size_t out_cap) {
    int pipefd[2];
    assert(pipe(pipefd) == 0);
    pid_t pid = fork();
    assert(pid >= 0);
    if (pid == 0) {
        close(pipefd[0]);
        dup2(pipefd[1], STDOUT_FILENO);
        close(pipefd[1]);
        if (arg2) {
            execl(bin, bin, arg1, arg2, (char *)NULL);
        } else {
            execl(bin, bin, arg1, (char *)NULL);
        }
        _exit(127);
    }
    close(pipefd[1]);
    size_t total = 0;
    while (total + 1 < out_cap) {
        ssize_t r = read(pipefd[0], out + total, out_cap - 1 - total);
        if (r <= 0) break;
        total += (size_t)r;
    }
    out[total] = '\0';
    close(pipefd[0]);
    int status = 0;
    assert(waitpid(pid, &status, 0) == pid);
    assert(WIFEXITED(status));
    return WEXITSTATUS(status);
}

int main(int argc, char **argv) {
    if (argc != 3) {
        fprintf(stderr, "Usage: %s <helper-bin> <mock-lib.so>\n", argv[0]);
        return 1;
    }
    const char *bin = argv[1];
    const char *mock_so = argv[2];
    char state_path[256];
    snprintf(state_path, sizeof(state_path), "/tmp/cornice_laser_first_test_%d", (int)getpid());
    remove(state_path);

    setenv("CORNICE_OPENVR_LIB", mock_so, 1);
    setenv("MOCK_OPENVR_STATE", state_path, 1);
    unsetenv("MOCK_OPENVR_OFFLINE");
    unsetenv("MOCK_OPENVR_WRITE_FAIL");

    char out[256];

    /* 1. Default stock state reads true */
    assert(run_helper(bin, "get", NULL, out, sizeof(out)) == 0);
    assert(strcmp(out, "preferGamepadMode=true\n") == 0);

    /* 2. Set false -> laser first active */
    assert(run_helper(bin, "set", "false", out, sizeof(out)) == 0);
    assert(strcmp(out, "preferGamepadMode=false\n") == 0);
    assert(run_helper(bin, "get", NULL, out, sizeof(out)) == 0);
    assert(strcmp(out, "preferGamepadMode=false\n") == 0);

    /* 3. Remove reverts to stock default (true) */
    assert(run_helper(bin, "set", "remove", out, sizeof(out)) == 0);
    assert(strcmp(out, "preferGamepadMode=true\n") == 0);

    /* 3b. Remove and get succeed cleanly even if runtime has no stock default (err=5) */
    setenv("MOCK_OPENVR_NO_DEFAULT", "1", 1);
    assert(run_helper(bin, "get", NULL, out, sizeof(out)) == 0);
    assert(strcmp(out, "preferGamepadMode=true\n") == 0);
    assert(run_helper(bin, "set", "false", out, sizeof(out)) == 0);
    assert(strcmp(out, "preferGamepadMode=false\n") == 0);
    assert(run_helper(bin, "set", "remove", out, sizeof(out)) == 0);
    assert(strcmp(out, "preferGamepadMode=true\n") == 0);
    unsetenv("MOCK_OPENVR_NO_DEFAULT");

    /* 4. Set true explicitly */
    assert(run_helper(bin, "set", "true", out, sizeof(out)) == 0);
    assert(strcmp(out, "preferGamepadMode=true\n") == 0);

    /* 5. Write error exits 1 */
    setenv("MOCK_OPENVR_WRITE_FAIL", "1", 1);
    assert(run_helper(bin, "set", "false", out, sizeof(out)) == 1);
    unsetenv("MOCK_OPENVR_WRITE_FAIL");

    /* 6. Offline vrserver exits 2 */
    setenv("MOCK_OPENVR_OFFLINE", "1", 1);
    assert(run_helper(bin, "set", "false", out, sizeof(out)) == 2);
    assert(run_helper(bin, "get", NULL, out, sizeof(out)) == 2);
    unsetenv("MOCK_OPENVR_OFFLINE");

    /* 7. Missing library exits 2 */
    setenv("CORNICE_OPENVR_LIB", "/nonexistent/libopenvr_api.so", 1);
    assert(run_helper(bin, "get", NULL, out, sizeof(out)) == 2);

    /* 8. Invalid argument exits 1 */
    assert(run_helper(bin, "set", "bogus", out, sizeof(out)) == 1);

    /* 9. vrpath with empty runtime array must not walk into subsequent keys */
    char tmp_cfg[256];
    char openvr_dir[288];
    char vrpath[320];
    snprintf(tmp_cfg, sizeof(tmp_cfg), "/tmp/cornice_lf_cfg_%d", (int)getpid());
    snprintf(openvr_dir, sizeof(openvr_dir), "%s/openvr", tmp_cfg);
    snprintf(vrpath, sizeof(vrpath), "%s/openvrpaths.vrpath", openvr_dir);
    assert(mkdir(tmp_cfg, 0700) == 0);
    assert(mkdir(openvr_dir, 0700) == 0);
    FILE *vf = fopen(vrpath, "wb");
    assert(vf != NULL);
    fputs("{\"config\":[\"/tmp\"],\"runtime\":[],\"log\":[\"/should/not/match\"]}\n", vf);
    fclose(vf);
    unsetenv("CORNICE_OPENVR_LIB");
    setenv("XDG_CONFIG_HOME", tmp_cfg, 1);
    /* Must not crash or load bogus path (falls back to /opt/steamvr or exits 2 if absent) */
    int rc_vrpath = run_helper(bin, "get", NULL, out, sizeof(out));
    assert(rc_vrpath == 0 || rc_vrpath == 2);
    remove(vrpath);
    rmdir(openvr_dir);
    rmdir(tmp_cfg);

    remove(state_path);
    printf("test_laser_first: all assertions passed\n");
    return 0;
}

#endif
