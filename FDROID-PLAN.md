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
  versionName=0.1.4
  versionCode=104
  ```
  Formula: `major*10000 + minor*100 + patch`. The highest code shipped so far is 12 (run number of `v0.1.3`), so no offset is needed.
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
- [ ] Check which AGP, Gradle and JDK F-Droid's build server supports right now (look at recent merged recipes in fdroiddata that use AGP 9.x). `compileSdk 37` with `minorApiLevel = 2`, AGP 9.5.3 and Gradle 9.9.4 may be newer than what their buildserver has.
- [ ] If they're too new, either wait or pin versions F-Droid can build. Their SDK tooling can usually install the platform you request, so the JDK and AGP are the more likely problems.
- [ ] Do a clean release build with no keystore and no `local.properties`: `./gradlew :app-android:assembleRelease`.

### 4. Store metadata (fastlane layout, read from the repo)
- [x] `fastlane/metadata/android/en-US/title.txt`: `Lira`
- [x] `short_description.txt`
- [x] `full_description.txt`: review it; add what's not supported yet if you want
- [x] `images/icon.png`: 512×512 (from `art/icon.png`)
- [ ] `images/phoneScreenshots/1.png` … : 3 to 6 screenshots (you take them)
- [x] `changelogs/104.txt`
- [ ] Optional: `images/featureGraphic.png` (1024×500)

### 5. Cut the first F-Droid-ready release
- [ ] Merge steps 1–4 to main and let CI tag `v0.1.4` (or whatever version you choose).
- [ ] Check that the tag's commit has the matching `version.properties`.

### 6. Write and test the F-Droid recipe
- [ ] Install fdroidserver (`pipx install fdroidserver` or the Arch package) and fork https://gitlab.com/fdroid/fdroiddata.
- [ ] Add `metadata/dev.lira.yml`:
  ```yaml
  Categories:
    - Multimedia
  License: GPL-3.0-or-later
  AuthorName: <your name or handle>
  SourceCode: https://github.com/luccaugusto/Lira
  IssueTracker: https://github.com/luccaugusto/Lira/issues
  Changelog: https://github.com/luccaugusto/Lira/releases

  AutoName: Lira

  RepoType: git
  Repo: https://github.com/luccaugusto/Lira.git

  Builds:
    - versionName: 0.1.4
      versionCode: 104
      commit: v0.1.4
      subdir: app-android
      gradle:
        - yes

  AutoUpdateMode: Version
  UpdateCheckMode: Tags ^v[0-9.]+$
  UpdateCheckData: app-android/version.properties|versionCode=(\d+)|.|versionName=(.+)
  CurrentVersion: 0.1.4
  CurrentVersionCode: 104
  ```
- [ ] In the fdroiddata checkout, run:
  - `fdroid readmeta`
  - `fdroid rewritemeta dev.lira` (normalizes the formatting)
  - `fdroid lint dev.lira`
  - `fdroid build -v -l dev.lira` (the real build; its scanner flags binaries anywhere in the repo, `desktop/` included)
  - `fdroid checkupdates --allow-dirty dev.lira` (confirms `UpdateCheckData` parses)
- [ ] Fix whatever the scanner or the build reports. Expect at least one round of fixes.

### 7. Submit
- [ ] Open a merge request to fdroiddata using their template.
- [ ] Answer reviewer comments. A first review usually takes days to a few weeks.
- [ ] After the merge, the app appears in the client within a few days of the next index build.

### Reproducible builds (decided: before the first submission)
F-Droid then publishes the GitHub APK, signed with your key, only when its own build of the tag is identical. Users can switch between the GitHub APK and F-Droid without reinstalling.
- [x] `dependenciesInfo` off (F-Droid rejects that Google-encrypted block anyway) and `vcsInfo` off in the release build.
- [ ] Check reproducibility locally: build the release APK of one commit twice from two clean clones in different paths, then compare with `diffoscope`, or with `apksigcopier compare` against the signed CI APK. Fix what differs (likely suspects: baseline profile, R8 output, absolute paths).
- [ ] Match F-Droid's JDK: check which JDK 21 their buildserver uses; CI uses Temurin 21.
- [ ] Add to the recipe:
  ```yaml
  Binaries: https://github.com/luccaugusto/Lira/releases/download/v%v/lira-%v.apk
  AllowedAPKSigningKeys: <sha256 of your signing cert, from apksigner verify --print-certs>
  ```
- [ ] The first F-Droid version must be a tag built by CI after this branch is merged (`v0.1.4`), so the GitHub APK carries the new build settings.

## Optional

### IzzyOnDroid (faster, no source build)
- [ ] Once there's a GitHub release with an APK and the fastlane metadata, open a request at https://gitlab.com/IzzyOnDroid/repo (issue template "inclusion request").
- [ ] Their scanner checks the APK for trackers and non-free libraries, and the review is usually quick.

## Watch out
- The planned in-app update check (PLAN.md, "Distributing the app") must be off in F-Droid builds, or F-Droid will ask for it to be removed or flagged. A build flag or a flavor that F-Droid builds without it works.
