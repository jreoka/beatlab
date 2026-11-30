# Beatlab desktop

A native desktop app for **https://beatlab.dill.moe**, built with
[Tauri](https://tauri.app) (Rust). It shows the Beatlab web player in a window
that uses the system's own web engine, so installers stay small:

- **Windows:** WebView2
- **macOS:** WebKit
- **Linux:** WebKitGTK

## Features

- **Single instance.** Opening Beatlab again focuses the existing window.
- **Remembers the window.** Size and position are restored on the next launch.
- **Tray icon** with Show and Quit.
- **Links to other websites** open in your normal browser.

## Building

You need Rust, Node 18+ and the platform prerequisites from
https://tauri.app/start/prerequisites/. On Debian/Ubuntu that's
`libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`.

```bash
cd desktop
npm ci
npx tauri build
```

The installers end up in `src-tauri/target/release/bundle/`.

The `Desktop apps` workflow (`.github/workflows/desktop.yml`) builds for all
three platforms on every push that touches `desktop/`. On `main`, it publishes
the installers to the **desktop-latest** GitHub release:

| Platform | Files |
| --- | --- |
| Windows | `*-setup.exe` installer, `.msi` |
| macOS | universal `.dmg` (Apple Silicon and Intel) |
| Linux | `.AppImage` (bundles GStreamer for audio), `.deb`, `.rpm` |

## Unsigned builds

The installers aren't code-signed, so each OS warns the first time you open one:

- **Windows:** SmartScreen shows "Windows protected your PC". Click **More
  info**, then **Run anyway**.
- **macOS:** right-click the app and choose **Open**. If macOS says the app is
  damaged, run `xattr -cr /Applications/Beatlab.app`.
- **Linux (`.deb`/`.rpm`):** audio playback needs the GStreamer plugins.
  The packages list them as dependencies.
