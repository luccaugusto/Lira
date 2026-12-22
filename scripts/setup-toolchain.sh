#!/usr/bin/env bash
# Installs JDK 21 and the Android SDK into the home folder (no root, no system packages)
# and points this project's Gradle build at them. Undo with scripts/remove-toolchain.sh.
set -euo pipefail

JDK_DIR="${LIRA_JDK_DIR:-$HOME/.local/jdk-21}"
SDK_DIR="${ANDROID_SDK_DIR:-$HOME/Android/Sdk}"
GRADLE_PROPS="$HOME/.gradle/gradle.properties"
PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

CMDLINE_TOOLS_ZIP="commandlinetools-linux-17093898_latest.zip"
CMDLINE_TOOLS_SHA1="004febf4fc1c08a429c3a8bb9811ce5b48c69652"
SDK_PACKAGES=("platform-tools" "platforms;android-37.2" "build-tools;37.0.0")

MARK_BEGIN="# >>> lira toolchain >>>"
MARK_END="# <<< lira toolchain <<<"

for tool in curl unzip tar python3 sha256sum sha1sum; do
    command -v "$tool" >/dev/null || { echo "Missing required tool: $tool" >&2; exit 1; }
done

case "$(uname -m)" in
    x86_64) jdk_arch=x64 ;;
    aarch64) jdk_arch=aarch64 ;;
    *) echo "Unsupported CPU architecture: $(uname -m)" >&2; exit 1 ;;
esac

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

if [ -x "$JDK_DIR/bin/java" ]; then
    echo "JDK already installed at $JDK_DIR"
else
    echo "Downloading JDK 21 (Eclipse Temurin)…"
    read -r jdk_url jdk_sha256 < <(
        curl -fsSL "https://api.adoptium.net/v3/assets/latest/21/hotspot?os=linux&architecture=$jdk_arch&image_type=jdk" |
            python3 -I -c 'import json, sys; p = json.load(sys.stdin)[0]["binary"]["package"]; print(p["link"], p["checksum"])'
    )
    [ -n "${jdk_url:-}" ] || { echo "Could not find a JDK 21 download for $jdk_arch" >&2; exit 1; }
    curl -fL --progress-bar -o "$tmp/jdk.tar.gz" "$jdk_url"
    echo "$jdk_sha256  $tmp/jdk.tar.gz" | sha256sum -c --quiet
    mkdir -p "$JDK_DIR"
    tar -xzf "$tmp/jdk.tar.gz" -C "$JDK_DIR" --strip-components=1
    echo "JDK installed at $JDK_DIR"
fi

sdkmanager="$SDK_DIR/cmdline-tools/latest/bin/sdkmanager"
if [ -x "$sdkmanager" ]; then
    echo "Android command-line tools already installed at $SDK_DIR"
else
    echo "Downloading Android command-line tools…"
    curl -fL --progress-bar -o "$tmp/cmdline-tools.zip" "https://dl.google.com/android/repository/$CMDLINE_TOOLS_ZIP"
    echo "$CMDLINE_TOOLS_SHA1  $tmp/cmdline-tools.zip" | sha1sum -c --quiet
    unzip -q "$tmp/cmdline-tools.zip" -d "$tmp/cmdline-tools"
    mkdir -p "$SDK_DIR/cmdline-tools"
    rm -rf "$SDK_DIR/cmdline-tools/latest"
    mv "$tmp/cmdline-tools/cmdline-tools" "$SDK_DIR/cmdline-tools/latest"
fi

export JAVA_HOME="$JDK_DIR"
echo "Review and accept the Android SDK licenses:"
"$sdkmanager" --sdk_root="$SDK_DIR" --licenses
echo "Installing SDK packages: ${SDK_PACKAGES[*]}"
"$sdkmanager" --sdk_root="$SDK_DIR" "${SDK_PACKAGES[@]}"

echo "sdk.dir=$SDK_DIR" > "$PROJECT_DIR/local.properties"

# Gradle reads the JDK location from the user-level properties file; the block is marked so removal can find it.
mkdir -p "$(dirname "$GRADLE_PROPS")"
touch "$GRADLE_PROPS"
sed -i "/^$MARK_BEGIN\$/,/^$MARK_END\$/d" "$GRADLE_PROPS"
{
    echo "$MARK_BEGIN"
    echo "org.gradle.java.home=$JDK_DIR"
    echo "org.gradle.java.installations.paths=$JDK_DIR"
    echo "$MARK_END"
} >> "$GRADLE_PROPS"

cat <<EOF

Done. Build with:
  cd $PROJECT_DIR
  ./gradlew :shared:testAndroidHostTest :app-android:assembleDebug

The debug APK lands in app-android/build/outputs/apk/debug/.
Install it on a USB-connected phone with:
  $SDK_DIR/platform-tools/adb install -r app-android/build/outputs/apk/debug/app-android-debug.apk
EOF
