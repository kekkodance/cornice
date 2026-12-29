CC ?= gcc
HOST_ARCH := $(shell uname -m 2>/dev/null)
ifeq ($(HOST_ARCH),aarch64)
AARCH64_CC ?= $(CC)
else
AARCH64_CC ?= aarch64-linux-gnu-gcc
endif

COMMON_CFLAGS := -Os -flto -Wall -Wextra -Werror -fPIC -fvisibility=hidden \
	-ffunction-sections -fdata-sections
AARCH64_CPU_FLAG := $(shell $(AARCH64_CC) -mcpu=cortex-a720+nosve -x c -c /dev/null -o /dev/null 2>/dev/null && echo -mcpu=cortex-a720+nosve || echo -march=armv8.2-a)
AARCH64_CFLAGS := $(COMMON_CFLAGS) $(AARCH64_CPU_FLAG)

COMMIT := $(shell git log -1 --format=%h --abbrev=12 -- modules/passtrue/frame modules/passtrue/version.h 2>/dev/null || echo local)

.PHONY: all aarch64 aarch64-core aarch64-rechargeables aarch64-laser-first aarch64-passtrue aarch64-fixdacsleep aarch64-arcturus-tweaks aarch64-fresh-paint bundles test clean

all: aarch64 bundles

dist:
	mkdir -p dist

aarch64: aarch64-core aarch64-rechargeables aarch64-laser-first aarch64-passtrue aarch64-fixdacsleep aarch64-arcturus-tweaks aarch64-fresh-paint

aarch64-core: | dist
	cd core && cargo build --locked --release --target aarch64-unknown-linux-musl
	cp core/target/aarch64-unknown-linux-musl/release/cornice dist/cornice

aarch64-rechargeables: | dist
	$(AARCH64_CC) $(AARCH64_CFLAGS) \
		-shared -Wl,--version-script=modules/rechargeables/driver/dlsym.map \
		-Wl,--as-needed -Wl,--gc-sections -Wl,-O1 -Wl,-z,max-page-size=4096 -Wl,--strip-all \
		-o dist/libframe_rechargeables.so \
		modules/rechargeables/driver/frame_rechargeables.c -lpthread -ldl -lm

aarch64-laser-first: | dist
	$(AARCH64_CC) -std=gnu11 -Os -flto -Wall -Wextra -Werror $(AARCH64_CPU_FLAG) \
		-ffunction-sections -fdata-sections \
		-Wl,--as-needed -Wl,--gc-sections -Wl,-O1 -Wl,--strip-all \
		-o dist/cornice-laser-first \
		modules/laser-first/laser_first.c -ldl

aarch64-passtrue: | dist
	$(AARCH64_CC) -std=c11 $(AARCH64_CFLAGS) -DPASSTRUE_COMMIT=$(COMMIT) \
		-shared -Wl,--version-script=modules/passtrue/frame/src/layer.map \
		-Wl,--as-needed -Wl,--gc-sections -Wl,-O1 -Wl,-z,max-page-size=4096 -Wl,--strip-all \
		-o dist/libVkLayer_frame_passtrue.so \
		modules/passtrue/frame/src/layer.c modules/passtrue/frame/src/spirv_patch.c -lpthread -lm

aarch64-fixdacsleep: | dist
	$(AARCH64_CC) -std=gnu11 -Os -Wall -Wextra -Werror $(AARCH64_CPU_FLAG) \
		-shared -fPIC -Wl,--as-needed -Wl,-O1 -Wl,-z,max-page-size=4096 -Wl,--strip-all \
		-o dist/libtypec_unbind_guard.so \
		modules/fixdacsleep/guard/typec_unbind_guard.c -ldl -pthread

aarch64-arcturus-tweaks: | dist
	$(AARCH64_CC) -std=gnu11 $(AARCH64_CFLAGS) \
		-shared -Wl,--version-script=modules/arcturus-tweaks/ui_hook.map \
		-Wl,--as-needed -Wl,--gc-sections -Wl,-O1 -Wl,-z,max-page-size=4096 -Wl,--strip-all \
		-o dist/libcornice_arcturus_ui.so \
		modules/arcturus-tweaks/camera_control_hook.c -ldl -lm

aarch64-fresh-paint: | dist
	tmp_dir="$$(mktemp -d)" && trap 'rm -rf "$$tmp_dir"' EXIT && \
		python3 modules/fresh-paint/embed_assets.py "$$tmp_dir/embedded_assets.h" && \
		$(AARCH64_CC) -std=gnu11 $(AARCH64_CFLAGS) \
			-I"$$tmp_dir" -Imodules/fresh-paint \
			-shared -Wl,--version-script=modules/fresh-paint/fresh_paint.map \
			-Wl,--as-needed -Wl,--gc-sections -Wl,-O1 -Wl,-z,max-page-size=4096 -Wl,--strip-all \
			-o dist/libcornice_fresh_paint.so \
			modules/fresh-paint/fresh_paint_hook.c -ldl -lpthread

bundles: | dist
	tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -czf dist/cornice-slo.tar.gz \
		-C modules/slo frame-slo.sh frame-slo-resume.sh \
		-C systemd cornice-slo.service cornice-slo-resume.service
	tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -czf dist/cornice-cheapdac.tar.gz \
		-C modules/cheapdac usb-dac-keepalive.sh cornice-cheapdac.service

test:
	python3 tools/test_release.py
	sh -n install.sh
	sh -n uninstall.sh
	sh -n status.sh
	sh -n core/ui/migration-preview.sh
	bash -n modules/slo/frame-slo.sh
	bash -n modules/slo/frame-slo-resume.sh
	bash -n modules/cheapdac/usb-dac-keepalive.sh
	if command -v node >/dev/null 2>&1; then node --check core/ui/inject.js && node --check core/ui/previews.js && node --check modules/fresh-paint/vrsettings-tagger.js && node --test core/ui/settings.test.cjs; fi
	tmp_dir="$$(mktemp -d)" && trap 'rm -rf "$$tmp_dir"' EXIT && \
		$(CC) -O1 -Wall -Wextra -Werror -o "$$tmp_dir/test_driver" modules/rechargeables/driver/test_driver.c -lpthread -ldl -lm && \
		"$$tmp_dir/test_driver" && \
		$(CC) -std=gnu11 -O1 -Wall -Wextra -Werror -fPIC -shared -DMOCK_OPENVR -o "$$tmp_dir/libmock_openvr.so" modules/laser-first/test_laser_first.c && \
		$(CC) -std=gnu11 -O1 -Wall -Wextra -Werror -o "$$tmp_dir/cornice-laser-first" modules/laser-first/laser_first.c -ldl && \
		$(CC) -std=gnu11 -O1 -Wall -Wextra -Werror -o "$$tmp_dir/test_laser_first" modules/laser-first/test_laser_first.c && \
		"$$tmp_dir/test_laser_first" "$$tmp_dir/cornice-laser-first" "$$tmp_dir/libmock_openvr.so" && \
		$(CC) -std=gnu11 -O1 -Wall -Wextra -Werror -o "$$tmp_dir/test_arcturus" modules/arcturus-tweaks/test_arcturus_tweaks.c -lm && \
		"$$tmp_dir/test_arcturus" && \
		python3 modules/fresh-paint/embed_assets.py "$$tmp_dir/embedded_assets.h" && \
		$(CC) -std=gnu11 -O1 -Wall -Wextra -Werror -I"$$tmp_dir" -Imodules/fresh-paint -o "$$tmp_dir/test_fresh_paint" modules/fresh-paint/test_fresh_paint.c && \
		"$$tmp_dir/test_fresh_paint" && \
		$(CC) -std=gnu11 -Os -Wall -Wextra -Werror -fPIC -fvisibility=hidden -I"$$tmp_dir" -Imodules/fresh-paint -shared -Wl,--version-script=modules/fresh-paint/fresh_paint.map -o "$$tmp_dir/libcornice_fresh_paint.so" modules/fresh-paint/fresh_paint_hook.c -ldl -lpthread && \
		$(CC) -std=gnu11 -Os -Wall -Wextra -Werror -shared -fPIC -o "$$tmp_dir/libtypec_unbind_guard.so" modules/fixdacsleep/guard/typec_unbind_guard.c -ldl -pthread
	cd core && cargo clippy --locked --all-targets -- -D warnings
	cd core && cargo test --locked

clean:
	rm -rf dist modules/fresh-paint/embedded_assets.h
	cd core && cargo clean
