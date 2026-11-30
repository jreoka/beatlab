# Beatlab mobile apps

Native clients for Beatlab that talk to the production server at
**https://beatlab.dill.moe** (set in `android/app/build.gradle.kts` →
`SERVER_URL` and `ios/project.yml` → `BEATLAB_SERVER_URL`).

Both apps use the same `/api/web/*` endpoints and bearer session token as the
web player. They include:

- Sign-in with username and password. When the server asks for a security
  check, two-factor code or account restore, the app opens the web sign-in
  page in an embedded browser and picks up the session token from there.
- Home (mixes, quick picks, recently played, albums, trending, artists),
  Search and Library (playlists, albums, artists, liked songs), plus
  playlist, album and artist pages.
- Background playback with lock screen, notification and Bluetooth controls.
  Likes, plays, skips and completions are sent back to the taste engine.
  When a queue runs out, radio picks are added automatically.
- Car support: **Android Auto** (`android/`) and **CarPlay** (`ios/`).

## Android (`android/`)

Kotlin, Jetpack Compose and Media3. `PlaybackService` is a
`MediaLibraryService`, and that's what Android Auto connects to. It provides
the Home / Library / Mixes browse tree, search, and voice playback
("Hey Google, play … on Beatlab").

```bash
cd mobile/android && ./gradlew assembleRelease
# → app/build/outputs/apk/release/app-release.apk
```

You need JDK 17+ and the Android SDK, either through `ANDROID_HOME` or a
`local.properties` file containing `sdk.dir=…`.

**Signing:** set `BEATLAB_KEYSTORE_FILE`, `BEATLAB_KEYSTORE_PASSWORD`,
`BEATLAB_KEY_ALIAS` and `BEATLAB_KEY_PASSWORD` to sign with your own key.
Without them, the release build is signed with the local debug key. Android
won't install an update over an app signed with a different key, so pick one
key and keep it.

**Android Auto with a sideloaded APK:** Android Auto hides apps that weren't
installed from the Play Store until you allow them. In the Android Auto
settings, tap *Version* 10 times to turn on developer mode. Then open the ⋮
menu → *Developer settings* and enable **Unknown sources**.

## iOS (`ios/`)

SwiftUI, AVPlayer and the CarPlay framework (`CPTabBarTemplate` with Home,
Mixes and Library tabs, plus the system Now Playing screen). The Xcode project
is generated from `project.yml` with [XcodeGen](https://github.com/yonaskolb/XcodeGen):

```bash
brew install xcodegen
cd mobile/ios && xcodegen generate && open Beatlab.xcodeproj
```

**CarPlay entitlement:** before a signed device build can show up in a real
car, Apple has to grant the `com.apple.developer.carplay-audio` entitlement.
Request it at https://developer.apple.com/contact/carplay/ and then
regenerate your provisioning profile. Until then, you can test CarPlay in
the iOS Simulator (*I/O → External Displays → CarPlay*). For a device build
without the entitlement, remove that key from `Beatlab/Beatlab.entitlements`.

## CI (`.github/workflows/mobile.yml`)

The workflow runs on every push that touches `mobile/` and can also be
started by hand. When it runs on `main`, it also publishes both files to the
**mobile-latest** release on the repository's Releases page, replacing the
previous builds. Every run also uploads two artifacts:

- `beatlab-android`: the release APK. It's signed with your key when the
  `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`
  and `ANDROID_KEY_PASSWORD` secrets are set.
- `beatlab-ios`: an **unsigned** `Beatlab-unsigned.ipa` by default. Tools such
  as AltStore or Sideloadly can re-sign it. To get a signed `Beatlab.ipa`
  instead, add these secrets:
  - `IOS_P12_BASE64`: your Apple Distribution certificate and key, exported
    as a .p12 file and base64-encoded
  - `IOS_P12_PASSWORD`
  - `IOS_PROFILE_BASE64`: the provisioning profile for `com.beatlab.app`,
    base64-encoded
  - `IOS_TEAM_ID`

  You can also set the repository variable `IOS_EXPORT_METHOD`
  (`ad-hoc` by default, or `app-store-connect`, `development`,
  `enterprise`).
