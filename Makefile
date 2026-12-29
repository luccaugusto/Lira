# Pins the build to the toolchain from scripts/setup-toolchain.sh, whatever JAVA_HOME the shell exports.
LIRA_JDK_DIR ?= $(HOME)/.local/jdk-21
ANDROID_SDK_DIR ?= $(HOME)/Android/Sdk

export JAVA_HOME := $(LIRA_JDK_DIR)
export ANDROID_HOME := $(ANDROID_SDK_DIR)

GRADLE := ./gradlew --console=plain
ADB := $(ANDROID_SDK_DIR)/platform-tools/adb
DEBUG_APK := app-android/build/outputs/apk/debug/app-android-debug.apk

.PHONY: all test repetitions debug release install clean stop desktop desktop-test desktop-run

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
