# Lira

An Android music client for Jellyfin. See [PLAN.md](PLAN.md) for the design and milestones.

## Building

Needs JDK 21 and the Android SDK (platform 37.2). `scripts/setup-toolchain.sh` installs both into your home folder (about 2.5–3 GB with Gradle's cache, no root needed) and `scripts/remove-toolchain.sh` removes them again.

```sh
make            # unit tests + debug APK
make install    # build and install the debug APK on a USB-connected phone
make release    # release APK (signed when keystore.properties is set up)
make repetitions  # list repeated Kotlin code (scripts/find-repetitions.py --help)
```

The Makefile points Gradle at the JDK and SDK from the setup script, whatever `JAVA_HOME` your shell exports. Override with `make LIRA_JDK_DIR=… ANDROID_SDK_DIR=…`.

## Desktop

A Rust desktop client lives in `desktop/` (see [desktop/PLAN.md](desktop/PLAN.md)). It needs a Rust toolchain, `libmpv`, `libxkbcommon` and `fontconfig` (Arch: `mpv libxkbcommon fontconfig`; Debian: `libmpv-dev libxkbcommon-dev`). `vulkan-icd-loader` is optional; without it rendering falls back to software.

```sh
make desktop       # release build, binary at desktop/target/release/lira
make desktop-run   # run a debug build
make desktop-test  # fmt, clippy and tests
```

Install it one of two ways:

- Arch: `cd desktop/packaging/arch && makepkg -si` builds and installs `lira-desktop-git` (binary, launcher entry and icon).
- Any Linux: download `lira-desktop-<version>-x86_64-linux.tar.gz` from the latest GitHub Release, extract it, put `lira` on your `PATH`, copy `dev.lira.Lira.desktop` to `~/.local/share/applications/` and `dev.lira.Lira.png` to `~/.local/share/icons/hicolor/1024x1024/apps/`.

## Release signing

Every push to `main` builds a signed APK and publishes it as a GitHub Release. The version is the next patch of the `major.minor` in `VERSION` (`0.1` → `v0.1.0`, `v0.1.1`, …); edit that file to move to a new line. To release an exact version, run the Release workflow by hand with a `version` input (`gh workflow run release.yml -f version=1.0.0`). A newer push cancels a release still in progress. The workflow needs these repository secrets:

| Secret | Value |
|---|---|
| `LIRA_KEYSTORE_BASE64` | `base64 -w0 release.jks` |
| `LIRA_STORE_PASSWORD` | keystore password |
| `LIRA_KEY_ALIAS` | key alias |
| `LIRA_KEY_PASSWORD` | key password |

Create the keystore once and keep it safe; every update must be signed with the same key:

```sh
keytool -genkeypair -v -keystore release.jks -alias lira -keyalg RSA -keysize 4096 -validity 10000
```

To sign locally, create `keystore.properties` in the project root (it is git-ignored):

```properties
store_file=/absolute/path/to/release.jks
store_password=...
key_alias=lira
key_password=...
```
