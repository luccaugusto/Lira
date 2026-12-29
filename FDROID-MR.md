<!-- Merge request text for "New app: Lira" on fdroiddata. Open with:
glab mr create -R fdroid/fdroiddata --head luccaaugusto/fdroiddata -s dev.lira -b master -t "New app: Lira" -d "$(sed '1,4d' FDROID-MR.md)" -l "New App"
Update metadata/dev.lira.yml to the latest release first. -->

## Abstract for new app inclusion

### Please introduce the functions and usage of your app in summary, and also attach some screenshots.

Lira is a music client for Jellyfin. You sign in to your own Jellyfin server and play your library.

- A queue like the big streaming apps: "Add to queue" songs play first, then the rest of the album or playlist.
- Download albums, playlists and favourites for offline listening, with optional server-side conversion.
- Offline-first: every screen works without a connection. Songs that are not downloaded are greyed out.
- Fast local search, also offline.
- Plays made offline are reported to the server later, with their real date.
- Notification, lock-screen, headset and Bluetooth controls.

![Home](https://raw.githubusercontent.com/luccaugusto/Lira/main/fastlane/metadata/android/en-US/images/phoneScreenshots/1.jpg) ![Library](https://raw.githubusercontent.com/luccaugusto/Lira/main/fastlane/metadata/android/en-US/images/phoneScreenshots/2.jpg) ![Account](https://raw.githubusercontent.com/luccaugusto/Lira/main/fastlane/metadata/android/en-US/images/phoneScreenshots/3.jpg)

### Please elaborate why you wrote this app. Please highlight the unique functions it provides over other similar apps in F-Droid.

I wanted a Jellyfin music client with a predictable queue (separate "next in queue" and "next from") and downloads that keep working offline. Downloaded playlists stay in sync with the server, files resume after interruptions, and the whole app reads from a local database, so there is no separate offline mode.

## Checklist

### Policy

* [ ] The app complies with the [inclusion policy](https://f-droid.org/docs/Inclusion_Policy). **We require the app the be actively maintained for at least 6 month in public.** If the exceptions apply here, please declare that.
* [x] The original app author has been notified (and does not oppose the inclusion). I am the author.
* [x] The upstream app source code repo contains the app metadata in a [Fastlane](https://gitlab.com/snippets/1895688) or [Triple-T](https://gitlab.com/snippets/1901490) folder structure. The summary and description must be included and images, icon, and changelog should also be provided for better user experience. The `en-US` locale must be included.

### Docs

* [x] Please read [the guide](https://gitlab.com/fdroid/fdroiddata/-/blob/master/CONTRIBUTING.md) first if this is your first contribution.
* [x] Please make sure your metadata follows the best practice in [our templates](https://gitlab.com/fdroid/fdroiddata/tree/master/templates).
* [x] Please read the [Build Metadata Reference](https://f-droid.org/docs/Build_Metadata_Reference/) and make sure your metadata is valid.
* [x] Please read the [Quick Start Guide](https://f-droid.org/en/docs/Submitting_to_F-Droid_Quick_Start_Guide/).

### Merge Request Setup

* [x] The title of this merge request should follow "New app: app name" format.
* [x] Please make sure your fdroiddata fork is public and your branch is not protected.
* [x] Please read [our Git guide](https://gitlab.com/fdroid/wiki/-/wikis/Tips-for-fdroiddata-contributors/Git-Usage) if you don't know how to rebase your branch. Don't rebase your branch if there is no conflict.
* [x] All related [fdroiddata](https://gitlab.com/fdroid/fdroiddata/issues) and [RFP issues](https://gitlab.com/fdroid/rfp/issues) have been referenced in this merge request. There are none.
* [x] Please only submit one app in one MR.

### Metadata

* [x] Metadata must be put in `metadata/<applicationId>.yml`.
* [x] Metadata must be a valid YAML file.
* [x] Metadata must use LF as line ending.
* [x] Don't add summary/description/changelog/images or anything that should be provided in upstream repo.
* [x] Releases are tagged and auto update is enabled unless there is a special reason.
* [x] There is an issue tracker and contact info of the author so that we can report bugs and contact the author.
* [x] An AuthorName must be added. It doesn't need to be the real name.
* [x] External repos are added as git submodules instead of srclibs. There are none.
* [x] Enable [Reproducible Builds](https://f-droid.org/docs/Reproducible_Builds). `fdroid build` locally matches the signed GitHub APK; `Binaries` and `AllowedAPKSigningKeys` are set.
* [x] Setup abi split if the APK is large and the splitted ones can be much smaller. The APK is about 9 MB.
* [x] Only the latest versions should be kept in the metadata before it's merged.
* [x] Don't add any disabled versions in the metadata.
* [x] The `commit` field should be the full hash.
* [x] Choose exact categories from the [list](https://gitlab.com/fdroid/fdroiddata/-/blob/master/config/categories.yml).

### Pipeline

* [ ] All pipelines should pass.
* [ ] All warnings and errors in the Reports tab should be fixed or explained.
* [x] F-Droid CI runners are under GitLab's FOSS program, so there's no need for you to pay for any CI time.

/label ~"New App"
