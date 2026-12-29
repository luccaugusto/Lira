# Where desktop-install puts the desktop app. The install builds as you, then copies with sudo;
# pass SUDO= when staging into a DESTDIR you own.
DESKTOP_PREFIX ?= /usr/local
SUDO ?= sudo

# Pins the build to the toolchain from scripts/setup-toolchain.sh, whatever JAVA_HOME the shell exports.
LIRA_JDK_DIR ?= $(HOME)/.local/jdk-21
ANDROID_SDK_DIR ?= $(HOME)/Android/Sdk

export JAVA_HOME := $(LIRA_JDK_DIR)
export ANDROID_HOME := $(ANDROID_SDK_DIR)

GRADLE := ./gradlew --console=plain
ADB := $(ANDROID_SDK_DIR)/platform-tools/adb
DEBUG_APK := app-android/build/outputs/apk/debug/app-android-debug.apk

.PHONY: all test repetitions debug release install clean stop desktop desktop-test desktop-run desktop-install desktop-uninstall

all: test debug

test:
	$(GRADLE) :shared:testAndroidHostTest

repetitions:
	scripts/find-repetitions.py

debug:
	$(GRADLE) :app-android:assembleDebug

release:
	$(GRADLE) :app-android:assembleRelease

install: debug
	$(ADB) install -r $(DEBUG_APK)

clean:
	$(GRADLE) clean

stop:
	$(GRADLE) --stop

desktop:
	cd desktop && cargo build --release

desktop-test:
	cd desktop && cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo build --workspace

desktop-run:
	cd desktop && cargo run

desktop-install: desktop
	$(SUDO) install -Dm755 desktop/target/release/lira $(DESTDIR)$(DESKTOP_PREFIX)/bin/lira
	$(SUDO) install -Dm644 desktop/packaging/dev.lira.Lira.desktop $(DESTDIR)$(DESKTOP_PREFIX)/share/applications/dev.lira.Lira.desktop
	for size in 256 512; do \
		$(SUDO) install -Dm644 desktop/packaging/icons/dev.lira.Lira-$$size.png $(DESTDIR)$(DESKTOP_PREFIX)/share/icons/hicolor/$${size}x$${size}/apps/dev.lira.Lira.png; \
	done
	-$(SUDO) update-desktop-database -q $(DESTDIR)$(DESKTOP_PREFIX)/share/applications

desktop-uninstall:
	$(SUDO) rm -f $(DESTDIR)$(DESKTOP_PREFIX)/bin/lira \
		$(DESTDIR)$(DESKTOP_PREFIX)/share/applications/dev.lira.Lira.desktop \
		$(DESTDIR)$(DESKTOP_PREFIX)/share/icons/hicolor/256x256/apps/dev.lira.Lira.png \
		$(DESTDIR)$(DESKTOP_PREFIX)/share/icons/hicolor/512x512/apps/dev.lira.Lira.png
