#!/usr/bin/env bash
# Removes what scripts/setup-toolchain.sh installed. Asks before each deletion.
set -euo pipefail

JDK_DIR="${LIRA_JDK_DIR:-$HOME/.local/jdk-21}"
SDK_DIR="${ANDROID_SDK_DIR:-$HOME/Android/Sdk}"
GRADLE_HOME_DIR="$HOME/.gradle"
GRADLE_PROPS="$GRADLE_HOME_DIR/gradle.properties"
PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

MARK_BEGIN="# >>> lira toolchain >>>"
MARK_END="# <<< lira toolchain <<<"

confirm() {
    local answer
    read -r -p "$1 [y/N] " answer
    [[ "$answer" == [yY]* ]]
}

remove_dir() {
    local dir="$1" what="$2"
    [ -e "$dir" ] || return 0
    local size
    size="$(du -sh "$dir" 2>/dev/null | cut -f1)"
    if confirm "Delete $what at $dir ($size)?"; then
        rm -rf "$dir"
        echo "Deleted $dir"
    fi
}

# Daemons keep files open in ~/.gradle and run on the JDK that is about to be deleted.
if [ -x "$JDK_DIR/bin/java" ]; then
    JAVA_HOME="$JDK_DIR" "$PROJECT_DIR/gradlew" -p "$PROJECT_DIR" --stop >/dev/null 2>&1 || true
fi

remove_dir "$JDK_DIR" "JDK 21"
remove_dir "$SDK_DIR" "the Android SDK (also used by Android Studio, if you install it)"
remove_dir "$HOME/.android" "Android tool settings and the debug signing key"

if confirm "Delete the whole Gradle cache at $GRADLE_HOME_DIR? Other Gradle projects will re-download their dependencies."; then
    rm -rf "$GRADLE_HOME_DIR"
    echo "Deleted $GRADLE_HOME_DIR"
elif [ -f "$GRADLE_PROPS" ]; then
    sed -i "/^$MARK_BEGIN\$/,/^$MARK_END\$/d" "$GRADLE_PROPS"
    [ -s "$GRADLE_PROPS" ] || rm "$GRADLE_PROPS"
    echo "Removed the Lira JDK setting from $GRADLE_PROPS"
fi

rm -f "$PROJECT_DIR/local.properties"
rm -rf "$PROJECT_DIR/.gradle" "$PROJECT_DIR/.kotlin" "$PROJECT_DIR/build" "$PROJECT_DIR"/*/build
echo "Removed the project's local build outputs."
