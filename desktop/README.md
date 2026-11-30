# Beatlab desktop

A native desktop app for **https://beatlab.dill.moe**, built with
[Tauri](https://tauri.app) (Rust). It shows the Beatlab web player in a window
that uses the system's own web engine, so installers stay small:

- **Windows:** WebView2
- **macOS:** WebKit
- **Linux:** WebKitGTK

## Features

- **Discord Rich Presence.** Shows "Listening to *song*" on your Discord
  profile, with the artist, cover art, a progress bar and a
  **Listen on Beatlab** button. The status clears when you pause and comes
  back when you resume. You can switch it off from the tray menu.
- **Single instance.** Opening Beatlab again focuses the existing window.
- **Remembers the window.** Size and position are restored on the next launch.
- **Tray icon** with Show, the Discord toggle, and Quit.
- **Links to other websites** open in your normal browser.

## How it works

`src-tauri/src/lib.rs` opens the server in the main window and injects a small
script. Every 2 seconds the script reads what the player is doing (Media
Session metadata plus the `#audio-el` element) and sends it to the Rust
`presence_update` command.

`src-tauri/capabilities/default.json` allows only `https://beatlab.dill.moe/*`
to call that command. `src-tauri/src/presence.rs` forwards the state to Discord
over its local IPC socket from a background thread. It only sends an update
when the song changes or the playback position jumps. If Discord isn't
running, it tries again every 15 seconds.

## Discord application ID

Rich Presence needs a Discord application ID. The application's name is what
Discord shows, as in "Listening to **Beatlab**".

1. Go to https://discord.com/developers/applications, choose **New
   Application**, and name it `Beatlab`.
2. Copy its **Application ID**.
3. In GitHub, add it as the repository **variable** `DISCORD_CLIENT_ID`
   (Settings → Secrets and variables → Actions → Variables). For local builds,
   export it as `BEATLAB_DISCORD_CLIENT_ID` instead.

Without an ID the app still works, but Rich Presence is turned off.

## Building

You need Rust, Node 18+ and the platform prerequisites from
https://tauri.app/start/prerequisites/. On Debian/Ubuntu that's
`libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`.

```bash
cd desktop
npm ci
BEATLAB_DISCORD_CLIENT_ID=<id> npx tauri build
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
