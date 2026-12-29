# Lira on F-Droid — Plan

Get the Android app into the main F-Droid repo, with IzzyOnDroid as an optional earlier channel.

## What's already fine

- No proprietary dependencies (no Play Services, Firebase, analytics).
- Only `google()`, `mavenCentral()` and `gradlePluginPortal()` repositories.
- The only committed binary is `gradle/wrapper/gradle-wrapper.jar`, which F-Droid accepts.
- The release build works without a keystore, because `signingConfigs.findByName("release")` returns null.
- Jellyfin is free software, so the app should not get the `NonFreeNet` anti-feature.

## Blocker: the version isn't in the source

`release.yml` picks the patch version from git tags and sets `versionCode` to `github.run_number`. F-Droid builds from a tagged commit and reads the version from files, so it cannot reproduce either value.

**Fix:** keep the full version in a committed file that both Gradle and F-Droid read.

## Steps

### 1. License
- [x] GPL-3.0-or-later.
- [x] `LICENSE` at the repo root.
- [x] Mentioned in `README.md`.
- [x] `license` in the desktop `Cargo.toml` files and the PKGBUILD.

### 2. Version in the source
- [x] Add `app-android/version.properties`:
  ```properties
  versionName=0.1.5
  versionCode=105
  ```
  Formula: `major*10000 + minor*100 + patch`. The highest code shipped so far is 12 (run number of the old-workflow `v0.1.4`), so no offset is needed. That tag predates `version.properties`, so the first F-Droid version is 0.1.5 (105).
- [x] In `app-android/build.gradle.kts`, read `versionName` and `versionCode` from that file and drop the `lira.versionCode` and `lira.versionName` properties.
- [x] Root `VERSION` file deleted.
- [x] Change `release.yml`:
  - Read the version from `version.properties` instead of computing the next patch.
  - When tag `v$version` already exists, skip the release instead of failing, so ordinary pushes to main don't break CI.
  - Remove `-Plira.versionName` and `-Plira.versionCode` from the build step.
  - `workflow_dispatch` kept without inputs (re-runs a release whose run failed).
  - `cancel-in-progress` off: a cancelled run could leave a tag without the desktop tarball, and the next run would skip it.
- [x] New release routine (documented in `README.md`): bump `version.properties`, add `fastlane/.../changelogs/<versionCode>.txt`, commit, push. CI tags and publishes.

### 3. Toolchain compatibility
- [x] F-Droid's build server can build this stack (checked 2026-12-29). Picocrypt-NG is published from AGP 9.5.3, Gradle 9.9.2 and compileSdk 37.2. Its next recipe, already merged, uses AGP 9.5.3, Gradle 9.9.4 and Kotlin 2.5.0, the same versions as Lira.
  - The build server runs Debian trixie, where the default JDK is OpenJDK 21. Gradle can't download JDKs there, so `jvmToolchain(21)` gets Debian's JDK 21.
  - gradlew-fdroid uses the wrapper's Gradle version as-is. Gradle 9.9.4 is in F-Droid's checksum log.
  - The recipe should install the platform: `sdkmanager "platforms;android-37.2"`.
- [x] Clean release build with no keystore and no `local.properties` works.

### 4. Store metadata (fastlane layout, read from the repo)
- [x] `fastlane/metadata/android/en-US/title.txt`: `Lira`
- [x] `short_description.txt`
- [x] `full_description.txt`: review it; add what's not supported yet if you want
- [x] `images/icon.png`: 512×512 (from `art/icon.png`)
- [x] `images/phoneScreenshots/`: home, library, account
- [x] `changelogs/105.txt`
- [ ] Optional: `images/featureGraphic.png` (1024×500)

### 5. Cut the first F-Droid-ready release
- [x] Steps 1–4 merged (PR #9). The old workflow had already used `v0.1.4`, so the first F-Droid release is `v0.1.5`.
- [ ] Check that the tag's commit has the matching `version.properties`.

### 6. Write and test the F-Droid recipe
- [x] Install fdroidserver (`pipx install fdroidserver` or the Arch package) and fork https://gitlab.com/fdroid/fdroiddata.
- [x] Add `metadata/dev.lira.yml`:
  ```yaml
  Categories:
    - Online Media Player
  License: GPL-3.0-or-later
  AuthorName: <your name or handle>
  SourceCode: https://github.com/luccaugusto/Lira
  IssueTracker: https://github.com/luccaugusto/Lira/issues
  Changelog: https://github.com/luccaugusto/Lira/releases

  AutoName: Lira

  RepoType: git
  Repo: https://github.com/luccaugusto/Lira.git

  Builds:
    - versionName: 0.1.5
      versionCode: 105
      commit: 24730127286db2b90c829d4a915fdaa514e6168a  # v0.1.5; F-Droid wants the full hash
      subdir: app-android
      sudo:
        - apt-get update
        - apt-get install -y openjdk-21-jdk-headless
        - update-java-alternatives --set java-1.21.0-openjdk-amd64
      gradle:
        - yes
      prebuild: sdkmanager "platforms;android-37.2"

  AllowedAPKSigningKeys: 66fc3394102d9c835ae50c941dd1bb02a1b4d02e38569092f1d318b3eba964a6
  Binaries: https://github.com/luccaugusto/Lira/releases/download/v%v/lira-%v.apk

  AutoUpdateMode: Version
  UpdateCheckMode: Tags ^v[0-9.]+$
  UpdateCheckData: app-android/version.properties|versionCode=(\d+)|.|versionName=(.+)
  CurrentVersion: 0.1.5
  CurrentVersionCode: 105
  ```
- [x] In the fdroiddata checkout, run:
  - `fdroid readmeta`
  - `fdroid rewritemeta dev.lira` (normalizes the formatting)
  - `fdroid lint dev.lira`
  - `fdroid build -v -l dev.lira` (the real build; its scanner flags binaries anywhere in the repo, `desktop/` included)
  - `fdroid checkupdates --allow-dirty dev.lira` (confirms `UpdateCheckData` parses)
- [x] Results (2026-12-29, fdroidserver 2.4.6): lint clean, the scanner found nothing, the build of `v0.1.5` succeeded and matched the signed GitHub APK, and checkupdates parses `version.properties`.
  - The recipe is committed on branch `dev.lira` in `~/repos/fdroiddata`.
  - Local builds need `gradle: ~/repos/gradlew-fdroid/gradlew-fdroid` in fdroiddata's `config.yml`, because the pipx package doesn't ship it. Don't commit `config.yml`.

### 7. Submit
- [ ] **Blocker:** F-Droid's inclusion policy wants the app actively maintained in public for at least 6 months. The repo went public on 2026-12-22, so the earliest submission is about 2027-06-22, unless reviewers grant an exception. When you submit, update the recipe to the latest release.
- [x] Forked to https://gitlab.com/luccaaugusto/fdroiddata (public); branch `dev.lira` pushed, not protected.
- [ ] Around 2027-06-22: update the recipe to the latest release (`versionName`, `versionCode`, full `commit` hash, `CurrentVersion*`), run `fdroid lint` and `fdroid build`, push, then open the MR with the text and command in `FDROID-MR.md`. The fork's `master` will be behind by then; rebase `dev.lira` on upstream `master` first.
- [ ] Open a merge request to fdroiddata using their template.
- [ ] Answer reviewer comments. A first review usually takes days to a few weeks.
- [ ] After the merge, the app appears in the client within a few days of the next index build.

### Reproducible builds (decided: before the first submission)
F-Droid then publishes the GitHub APK, signed with your key, only when its own build of the tag is identical. Users can switch between the GitHub APK and F-Droid without reinstalling.
- [x] `dependenciesInfo` off (F-Droid rejects that Google-encrypted block anyway) and `vcsInfo` off in the release build.
- [x] Reproducible locally (2026-12-29): the unsigned release APK of the same commit came out byte-identical in all three builds: two clean clones in different paths (Temurin 21.0.13.1, 22 CPUs) and one in a Debian trixie container (Debian OpenJDK 21.0.13.1, 4 CPUs).
- [x] `fdroid build` confirmed `v0.1.5` matches the CI-signed APK. If a later version stops matching, check the baseline profile and the CPU count first.
- [x] `AllowedAPKSigningKeys` filled in from `apksigner verify --print-certs` (same certificate for every release).
- [ ] The first F-Droid version must be a tag built by CI after this branch is merged (`v0.1.5`), so the GitHub APK carries the new build settings.

## Optional

### IzzyOnDroid (faster, no source build)
- [ ] Once there's a GitHub release with an APK and the fastlane metadata, open a request at https://gitlab.com/IzzyOnDroid/repo (issue template "inclusion request").
- [ ] Their scanner checks the APK for trackers and non-free libraries, and the review is usually quick.

## Watch out
- The planned in-app update check (PLAN.md, "Distributing the app") must be off in F-Droid builds, or F-Droid will ask for it to be removed or flagged. A build flag or a flavor that F-Droid builds without it works.
