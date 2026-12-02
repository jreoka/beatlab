# Beatlab mobile apps

The Android and iOS apps run the real Beatlab web player from
**https://beatlab.dill.moe** in a full-screen web view, so the experience is
the same as the PWA. That covers sign-in (including the security check, 2FA
and account restore), every screen and setting, lyrics, Listen Together, and
any change you deploy to the web player. The server URL is set in
`android/app/build.gradle.kts` (`SERVER_URL`) and in `ios/project.yml`
(`BEATLAB_SERVER_URL`).

The native layer adds what a browser tab can't do:

- **Background playback.** Music keeps playing with the screen off or the app
  closed.
- **System media controls.** The lock screen, notification (Android), Control
  Center (iOS), and Bluetooth/headset buttons all control the web player.
- **Car support.** **Android Auto** and **CarPlay** have Home, Mixes and
  Library screens, with search on Android Auto. Choosing a song there plays it
  in the web player, and the car's Now Playing screen mirrors it.
- **Haptics.** The web player's tap and swipe haptics work in both apps. On
  Android the web view's `navigator.vibrate` needs the `VIBRATE` permission;
  on iOS, which has no `navigator.vibrate`, the bridge plays them with UIKit's
  feedback generators.

### How the bridge works

A script injected before the page loads does three things:

1. It captures the web player's Media Session handlers (`play`, `pause`,
   `nexttrack`, `previoustrack`, `seekto`) so native controls can call them.
2. Every second, and whenever playback changes, it reports the track,
   position and play state to native code. It also passes the session token,
   which the car screens use to call the API.
3. It exposes `__beatlabNative.playTracks()`, which calls the web player's
   `window.BeatlabNative.playTracks()` hook in `src/web/app.js`. That's how
   the car screens start a song.

Native messages are accepted only from the `https://beatlab.dill.moe` main
frame.

## Android (`android/`)

Kotlin, Android WebView (`web/WebHost.kt`) and Media3.

- `WebHost` owns one WebView for the lifetime of the app process, so the web
  player keeps running after the screen is closed. When Android Auto starts
  the app, it runs without a screen.
- `playback/WebPlayer.kt` is a Media3 `SimpleBasePlayer` that mirrors the web
  player.
- `PlaybackService` is a `MediaLibraryService` built on it. It provides the
  media notification and lock-screen controls, and serves Android Auto's
  browse tree, search and voice playback ("Hey Google, play … on Beatlab").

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

**Android Auto with a sideloaded APK:** Android Auto hides media apps that
weren't installed from the Play Store. Until you allow them, Beatlab shows up
in the car only as generic "media playing on your phone" (the same as the PWA
in Chrome). It has no Home/Mixes/Library tabs or search, and tapping it asks
you to unlock or continue on your phone. To allow it:

1. On the phone, open the Android Auto settings (Settings → Connected devices
   → Connection preferences → Android Auto) and tap *Version* about 10 times,
   then confirm, to turn on developer mode.
2. In the ⋮ menu, open *Developer settings* and turn on **Unknown sources**.
3. Unplug or disconnect from the car (or force-stop Android Auto) and reconnect.
   Beatlab should now appear in the car's app launcher with its own tabs.
   If it doesn't, check the car's launcher customisation (*Customise launcher*
   in the Android Auto settings) and make sure Beatlab is shown.

Open Beatlab on the phone once after installing it, so the car screens have
your session.

**Audio focus:** the WebView's media session takes audio focus when the page
starts playing, and handles calls, other music apps and navigation prompts.
The app must not request focus as well: the two would take it from each other
and pause every song as soon as it starts. `playback/BecomingNoisy.kt` only
pauses playback when headphones or the car disconnect.

**Playing with the phone locked:** a locked phone in Doze gives apps no
network unless they run a foreground service, and Media3 only starts one when
the player says it's playing or buffering. So when play is pressed in the car
before the web player has a track, `WebPlayer` reports a "Starting…"
placeholder in the buffering state straight away, before any network call.
That promotes the service to the foreground while Android still allows it
(just after the button press), and the page and stream can then load without
unlocking the phone.

**Playback log:** long-press the app icon → *Share playback log* to send a
timeline of what the player, audio focus and Android were doing. It's useful
when playback misbehaves in the car or with the screen locked.

## iOS (`ios/`)

SwiftUI, WKWebView (`WebBridge.swift`) and the CarPlay framework.

- `WebBridge` owns the web view and sets the audio session to `.playback` for
  background audio.
- It mirrors the web player into `MPNowPlayingInfoCenter` and handles
  `MPRemoteCommandCenter` commands, which covers the lock screen, Control
  Center and CarPlay's Now Playing screen.
- The CarPlay scene uses a `CPTabBarTemplate` with Home, Mixes and Library
  tabs.
- For CarPlay, open Beatlab on the phone at least once after it's installed,
  so the web player has your session.

The Xcode project is generated from `project.yml` with
[XcodeGen](https://github.com/yonaskolb/XcodeGen):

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
started by hand. When it runs on `main`, it also publishes the builds to the
**mobile-latest** release on the repository's Releases page. Each platform
publishes on its own as soon as its build passes: if the iOS build fails or
can't get a macOS runner, the new APK still goes out and the previous IPA
stays up (and the other way round). The release notes show which build and
commit each file came from. Every run also uploads two artifacts:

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
