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

A Rust desktop client lives in `desktop/` (see [desktop/PLAN.md](desktop/PLAN.md)). It also plays music files from folders on disk, with or without a Jellyfin account (see [the local files design](desktop/docs/designs/2026-12-29-local-files.md)). It needs a Rust toolchain, `libmpv`, `libxkbcommon` and `fontconfig` (Arch: `mpv libxkbcommon fontconfig`; Debian: `libmpv-dev libxkbcommon-dev`). `vulkan-icd-loader` is optional; without it rendering falls back to software.

```sh
make desktop       # release build, binary at desktop/target/release/lira
make desktop-run   # run a debug build
make desktop-test  # fmt, clippy and tests
```

### Installing the desktop app

Each way installs the `lira` binary, a launcher entry and the icon. Start it from your app launcher or with `lira`.

**From source (any Linux).** Install the dependencies above, then from the repository root:

```sh
make desktop-install     # builds as you, then asks for your password to copy into /usr/local
make desktop-uninstall   # removes it again
```

Run it as yourself, not with `sudo make`: the build must not run as root. `DESKTOP_PREFIX=/usr` installs elsewhere.

**Arch package.** Builds from the latest `main` and installs `lira-desktop-git`, so pacman can update and remove it:

```sh
cd desktop/packaging/arch && makepkg -si
```

**Release tarball (any Linux, no Rust needed).** You still need `mpv` (for libmpv), `libxkbcommon` and `fontconfig`. Download `lira-desktop-<version>-x86_64-linux.tar.gz` from the latest GitHub Release, then:

```sh
tar -xzf lira-desktop-*-x86_64-linux.tar.gz && cd lira-desktop-*-x86_64-linux
sudo install -Dm755 lira /usr/local/bin/lira
sudo install -Dm644 dev.lira.Lira.desktop /usr/local/share/applications/dev.lira.Lira.desktop
sudo install -Dm644 dev.lira.Lira.png /usr/local/share/icons/hicolor/256x256/apps/dev.lira.Lira.png
```

If the launcher shows no icon, restart it; some launchers cache icons.

## Release signing

The app version lives in `app-android/version.properties` (`versionName`, and `versionCode` = `major*10000 + minor*100 + patch`). To release, bump both, add `fastlane/metadata/android/en-US/changelogs/<versionCode>.txt`, and push to `main`: the Release workflow builds a signed APK, tags `v<versionName>` and publishes it as a GitHub Release. Pushes that don't change the version release nothing. F-Droid builds from the same tags. The workflow needs these repository secrets:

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

## TODO

1. Revamp the logo.
2. Redesign the UI. add three dot button to serve as right click in desktop (keep right click)
3. allow for deleting playlists from jellyfin
4. Submit to F-Droid on 2027-06-22, after six months of public development (see [FDROID-PLAN.md](FDROID-PLAN.md)).

## License

Lira is free software under the [GNU General Public License v3.0 or later](LICENSE).
