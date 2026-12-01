import AVFoundation
import MediaPlayer
import UIKit
import WebKit

/// What the web player is doing, as reported by the injected bridge script.
struct WebPlayerState: Equatable {
    var title = ""
    var artist = ""
    var album = ""
    var artwork = ""
    /// The web player's track id (matches the API's), empty if unknown.
    var trackId = ""
    var liked = false
    var playing = false
    var position: Double = 0
    var duration: Double = 0

    var hasTrack: Bool { !title.isEmpty }
}

/// Owns the one WKWebView that runs the Beatlab web player (the PWA), and
/// connects it to iOS: lock screen / Control Center / headphone controls via
/// MPNowPlayingInfoCenter + MPRemoteCommandCenter, and CarPlay.
@MainActor
final class WebBridge: NSObject, ObservableObject {
    static let shared = WebBridge()

    @Published private(set) var state = WebPlayerState()
    /// Whether the page's top colour (theme-color) is light, so the status bar
    /// icons can switch to dark (light theme, full-screen player tint).
    @Published private(set) var pageIsLight = false
    let webView: WKWebView

    private var pageReady = false
    private var pending: [String] = []
    private var artworkURL: String?
    private var artworkImage: UIImage?

    private override init() {
        let config = WKWebViewConfiguration()
        config.allowsInlineMediaPlayback = true
        // CarPlay and headphone buttons start playback without a tap.
        config.mediaTypesRequiringUserActionForPlayback = []
        config.websiteDataStore = .default()
        // Keep WebKit's default "Mobile/15E148" and tag the app, so the
        // sessions list shows "Beatlab app on iOS" rather than a browser.
        config.applicationNameForUserAgent = "Mobile/15E148 BeatlabiOS/1"
        let script = WKUserScript(source: WebBridge.bridgeJS, injectionTime: .atDocumentStart, forMainFrameOnly: true)
        config.userContentController.addUserScript(script)

        webView = WKWebView(frame: .zero, configuration: config)
        super.init()

        config.userContentController.add(WeakMessageHandler(self), name: "beatlab")
        webView.navigationDelegate = self
        webView.uiDelegate = self
        webView.allowsBackForwardNavigationGestures = true
        webView.isOpaque = false
        webView.backgroundColor = UIColor(red: 0x0B / 255, green: 0x0B / 255, blue: 0x0D / 255, alpha: 1)
        webView.scrollView.backgroundColor = webView.backgroundColor
        // The page handles safe areas itself (viewport-fit=cover + env()).
        webView.scrollView.contentInsetAdjustmentBehavior = .never
        if #available(iOS 16.4, *) { webView.isInspectable = true }

        configureAudioSession()
        setupRemoteCommands()
        webView.load(URLRequest(url: URL(string: API.server + "/")!))
    }

    private func configureAudioSession() {
        // Lets audio keep playing with the screen locked or the app in the background.
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playback, mode: .default, policy: .longFormAudio)
        try? session.setActive(true)
    }

    // MARK: Commands to the web player

    func play() { run("window.__beatlabNative && __beatlabNative.command('play')") }
    func pause() { run("window.__beatlabNative && __beatlabNative.command('pause')") }
    func toggle() { state.playing ? pause() : play() }
    func next() { run("window.__beatlabNative && __beatlabNative.command('nexttrack')") }
    func previous() { run("window.__beatlabNative && __beatlabNative.command('previoustrack')") }
    func toggleLike() { run("window.__beatlabNative && __beatlabNative.toggleLike()") }
    func seek(to seconds: Double) { run("window.__beatlabNative && __beatlabNative.command('seekto', \(seconds))") }

    /// Plays tracks (raw WebTrack JSON from the API) in the web player.
    func play(_ tracks: [Track], startAt index: Int = 0, shuffle: Bool = false) {
        var list = tracks
        var start = index
        if shuffle {
            list.shuffle()
            start = 0
        }
        let objects = list.compactMap { try? JSONSerialization.jsonObject(with: Data($0.json.utf8)) }
        guard !objects.isEmpty,
              let data = try? JSONSerialization.data(withJSONObject: objects),
              let json = String(data: data, encoding: .utf8),
              // Pass the JSON as a string literal so nothing in it is executed.
              let literalData = try? JSONSerialization.data(withJSONObject: [json]),
              let literalArray = String(data: literalData, encoding: .utf8) else { return }
        let literal = String(literalArray.dropFirst().dropLast())
        run("window.__beatlabNative && __beatlabNative.playTracks(\(literal), \(max(0, start)))")
    }

    private func run(_ js: String) {
        if pageReady {
            webView.evaluateJavaScript(js, completionHandler: nil)
        } else {
            pending.append(js)
        }
    }

    // MARK: Bridge messages

    fileprivate func receive(_ message: WKScriptMessage) {
        guard message.frameInfo.isMainFrame,
              message.frameInfo.securityOrigin.host == URL(string: API.server)?.host,
              let body = message.body as? [String: Any] else { return }
        if !pageReady {
            pageReady = true
            pending.forEach { webView.evaluateJavaScript($0, completionHandler: nil) }
            pending.removeAll()
        }
        if let kind = body["haptic"] as? String {
            playHaptic(kind)
            return
        }
        if let light = body["light"] as? Bool, light != pageIsLight { pageIsLight = light }
        let token = body["token"] as? String ?? ""
        if token != (API.shared.token ?? "") { API.shared.setToken(token.isEmpty ? nil : token) }

        var next = WebPlayerState()
        if let s = body["state"] as? [String: Any] {
            next.title = s["title"] as? String ?? ""
            next.artist = s["artist"] as? String ?? ""
            next.album = s["album"] as? String ?? ""
            next.artwork = s["artwork"] as? String ?? ""
            next.trackId = s["id"] as? String ?? ""
            next.liked = s["liked"] as? Bool ?? false
            next.playing = !(s["paused"] as? Bool ?? true)
            next.position = (s["position"] as? NSNumber)?.doubleValue ?? 0
            next.duration = (s["duration"] as? NSNumber)?.doubleValue ?? 0
        }
        state = next
        updateNowPlaying()
    }

    // MARK: Haptics

    // iOS has no navigator.vibrate, so the web player's haptic() asks for these
    // by name through the bridge. It already checks the Haptic Feedback setting
    // and rate-limits, so each request is played as is.
    private let lightImpact = UIImpactFeedbackGenerator(style: .light)
    private let mediumImpact = UIImpactFeedbackGenerator(style: .medium)
    private let selection = UISelectionFeedbackGenerator()
    private let notification = UINotificationFeedbackGenerator()

    private func playHaptic(_ kind: String) {
        guard UIApplication.shared.applicationState == .active else { return }
        switch kind {
        case "tick": lightImpact.impactOccurred(intensity: 0.6)
        case "select": selection.selectionChanged()
        case "medium": mediumImpact.impactOccurred()
        case "success": notification.notificationOccurred(.success)
        case "warning": notification.notificationOccurred(.warning)
        default: lightImpact.impactOccurred()
        }
    }

    // MARK: Lock screen / Control Center / CarPlay Now Playing

    private func updateNowPlaying() {
        let center = MPNowPlayingInfoCenter.default()
        guard state.hasTrack else {
            center.nowPlayingInfo = nil
            center.playbackState = .stopped
            return
        }
        var info: [String: Any] = [
            MPMediaItemPropertyTitle: state.title,
            MPMediaItemPropertyArtist: state.artist,
            MPMediaItemPropertyAlbumTitle: state.album,
            MPMediaItemPropertyPlaybackDuration: state.duration,
            MPNowPlayingInfoPropertyElapsedPlaybackTime: state.position,
            MPNowPlayingInfoPropertyPlaybackRate: state.playing ? 1.0 : 0.0,
            MPNowPlayingInfoPropertyMediaType: MPNowPlayingInfoMediaType.audio.rawValue,
        ]
        if artworkURL == state.artwork, let img = artworkImage {
            info[MPMediaItemPropertyArtwork] = MPMediaItemArtwork(boundsSize: img.size) { _ in img }
        } else {
            loadArtwork(state.artwork)
        }
        center.nowPlayingInfo = info
        center.playbackState = state.playing ? .playing : .paused
    }

    private func loadArtwork(_ urlString: String) {
        guard artworkURL != urlString else { return }
        artworkURL = urlString
        artworkImage = nil
        guard let url = URL(string: urlString), url.scheme == "https" else { return }
        Task {
            guard let result = try? await URLSession.shared.data(from: url),
                  let img = UIImage(data: result.0), artworkURL == urlString else { return }
            artworkImage = img
            updateNowPlaying()
        }
    }

    private func setupRemoteCommands() {
        let c = MPRemoteCommandCenter.shared()
        c.playCommand.addTarget { [weak self] _ in self?.play(); return .success }
        c.pauseCommand.addTarget { [weak self] _ in self?.pause(); return .success }
        c.togglePlayPauseCommand.addTarget { [weak self] _ in self?.toggle(); return .success }
        c.nextTrackCommand.addTarget { [weak self] _ in self?.next(); return .success }
        c.previousTrackCommand.addTarget { [weak self] _ in self?.previous(); return .success }
        c.changePlaybackPositionCommand.addTarget { [weak self] event in
            guard let e = event as? MPChangePlaybackPositionCommandEvent else { return .commandFailed }
            self?.seek(to: e.positionTime)
            return .success
        }
    }

    // MARK: Injected script

    /// Runs before the web player loads: captures its Media Session handlers so
    /// native controls can call them, and reports the player state (and the
    /// session token, for CarPlay browsing) every second and on every change.
    private static let bridgeJS = """
    (function () {
      if (window.__beatlabNative || location.origin !== '\(API.server)') return;
      var handlers = {};
      try {
        var ms = navigator.mediaSession;
        var original = ms.setActionHandler.bind(ms);
        ms.setActionHandler = function (action, handler) {
          handlers[action] = handler;
          try { return original(action, handler); } catch (e) {}
        };
      } catch (e) {}
      function audio() { return document.getElementById('audio-el'); }
      function read() {
        try {
          var a = audio();
          if (!a) return null;
          // The page's own interface first: Android's WebView has no
          // navigator.mediaSession, so its metadata may never be set.
          var api = window.BeatlabNative, cur = api && api.current ? api.current() : null;
          var md = navigator.mediaSession && navigator.mediaSession.metadata;
          var title = (cur && cur.title) || (md && md.title) || '';
          var artist = (cur && cur.artist) || (md && md.artist) || '';
          var album = (cur && cur.album) || (md && md.album) || '';
          if (!title && cur) {
            // Older page: current() has only the id, so take the player bar's text.
            var t = document.getElementById('pb-title'), ar = document.getElementById('pb-artist');
            title = t ? (t.textContent || '').trim() : '';
            artist = artist || (ar ? (ar.textContent || '').trim() : '');
          }
          if (!title) return null;
          var cover = document.getElementById('pb-cover');
          var art = cover && cover.src.indexOf('https:') === 0 && cover.src.indexOf('/cover/default') < 0 ? cover.src : '';
          return {
            title: title, artist: artist, album: album, artwork: art,
            id: cur ? String(cur.id || '') : '', liked: !!(cur && cur.liked),
            paused: !!(a.paused || a.ended),
            position: isFinite(a.currentTime) ? a.currentTime : 0,
            duration: isFinite(a.duration) ? a.duration : 0
          };
        } catch (e) { return null; }
      }
      // Whether the page's theme-color (any CSS colour) is light. Null when unknown.
      var lastTheme = null, lastLight = null;
      function pageLight() {
        try {
          var meta = document.querySelector('meta[name="theme-color"]');
          var color = meta ? meta.getAttribute('content') || '' : '';
          if (!color || !document.body) return null;
          if (color === lastTheme) return lastLight;
          var probe = document.createElement('span');
          probe.style.display = 'none';
          probe.style.color = color;
          document.body.appendChild(probe);
          var rgb = (getComputedStyle(probe).color.match(/[\\d.]+/g) || []).map(Number);
          probe.remove();
          lastTheme = color;
          lastLight = rgb.length >= 3 ? (0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2]) > 160 : null;
          return lastLight;
        } catch (e) { return null; }
      }
      function report() {
        var token = '';
        try { token = localStorage.getItem('beatlab_token') || ''; } catch (e) {}
        try { window.webkit.messageHandlers.beatlab.postMessage({ state: read(), token: token, light: pageLight() }); } catch (e) {}
      }
      window.__beatlabNative = {
        command: function (action, arg) {
          var api = window.BeatlabNative, h = handlers[action], a = audio();
          if (api && api.command && api.command(action, arg)) {
            // handled by the page
          } else if (action === 'seekto') {
            if (h) h({ action: 'seekto', seekTime: arg }); else if (a) a.currentTime = arg;
          } else if (h) {
            h({ action: action });
          } else if (a) {
            if (action === 'play') a.play(); else if (action === 'pause') a.pause();
          }
          setTimeout(report, 150);
        },
        toggleLike: function () {
          var api = window.BeatlabNative;
          var ok = !!(api && api.toggleLike && api.toggleLike());
          setTimeout(report, 500); setTimeout(report, 1500);
          return ok;
        },
        playTracks: function (json, index) {
          var api = window.BeatlabNative;
          return !!(api && api.playTracks && api.playTracks(JSON.parse(json), index));
        },
        haptic: function (kind) {
          try { window.webkit.messageHandlers.beatlab.postMessage({ haptic: String(kind || 'tap') }); } catch (e) {}
        }
      };
      ['play', 'pause', 'ended', 'seeked', 'loadedmetadata', 'waiting', 'playing'].forEach(function (ev) {
        document.addEventListener(ev, report, true);
      });
      setInterval(report, 1000);
      document.addEventListener('DOMContentLoaded', report);
    })();
    """
}

// MARK: Navigation: stay on Beatlab, open everything else in Safari

extension WebBridge: WKNavigationDelegate, WKUIDelegate {
    private func isServer(_ url: URL?) -> Bool {
        url?.host == URL(string: API.server)?.host && url?.scheme == "https"
    }

    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction,
                 decisionHandler: @escaping @MainActor @Sendable (WKNavigationActionPolicy) -> Void) {
        let url = navigationAction.request.url
        let scheme = url?.scheme ?? ""
        if isServer(url) || ["about", "blob", "data"].contains(scheme) || navigationAction.targetFrame?.isMainFrame == false {
            decisionHandler(.allow)
            return
        }
        if let url { UIApplication.shared.open(url) }
        decisionHandler(.cancel)
    }

    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        pageReady = false
    }

    /// `target=_blank` links: open in Safari instead of a new web view.
    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                 for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        if let url = navigationAction.request.url {
            if isServer(url) { webView.load(URLRequest(url: url)) } else { UIApplication.shared.open(url) }
        }
        return nil
    }

    /// If the web content process is killed in the background, reload.
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        pageReady = false
        webView.reload()
    }
}

/// Avoids a retain cycle between WKUserContentController and the bridge.
private final class WeakMessageHandler: NSObject, WKScriptMessageHandler {
    weak var target: WebBridge?
    init(_ target: WebBridge) { self.target = target }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        MainActor.assumeIsolated { target?.receive(message) }
    }
}
