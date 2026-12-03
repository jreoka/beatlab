package com.beatlab.app.web

import android.annotation.SuppressLint
import android.content.Context
import android.content.MutableContextWrapper
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.view.ViewGroup
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import com.beatlab.app.api.Api
import com.beatlab.app.diag.PlaybackLog
import org.json.JSONArray
import org.json.JSONObject

/** What the web player is doing, as reported by the injected bridge script. */
data class WebPlayerState(
    val title: String = "",
    val artist: String = "",
    val album: String = "",
    val artwork: String = "",
    /** The web player's track id (matches the API's), empty if unknown. */
    val trackId: String = "",
    val liked: Boolean = false,
    val playing: Boolean = false,
    val buffering: Boolean = false,
    val positionMs: Long = 0,
    val durationMs: Long = 0,
    val reportedAt: Long = 0,
) {
    val hasTrack: Boolean get() = title.isNotEmpty()
}

/**
 * Owns the one WebView that runs the Beatlab web player (the PWA). It lives
 * as long as the app process so music keeps playing when the screen is off,
 * the activity is closed, or the app was started by Android Auto.
 *
 * The activity borrows the view while it's on screen ([attach]/[detach]).
 */
@SuppressLint("StaticFieldLeak") // Holds the application context only while detached.
object WebHost {
    private const val ORIGIN = Api.SERVER
    /** No state report for this long means the hidden page has been frozen. */
    private const val STALE_PAGE_MS = 20_000L
    private val main = Handler(Looper.getMainLooper())

    private var context: MutableContextWrapper? = null
    private var webView: WebView? = null
    private var pageReady = false
    /** The last page load failed (e.g. no network while the phone was dozing). */
    private var loadFailed = false
    private val pending = ArrayList<String>()

    var state = WebPlayerState()
        private set
    private val listeners = LinkedHashSet<(WebPlayerState) -> Unit>()

    /** Called for links that leave Beatlab; the activity opens them in a browser. */
    var openExternal: ((Uri) -> Unit)? = null
    /** Called (on the main thread) when the page switches between a light and a dark colour. */
    var onPageLightChanged: ((Boolean) -> Unit)? = null
        set(value) {
            field = value
            pageLight?.let { value?.invoke(it) }
        }
    private var pageLight: Boolean? = null

    /** Sets --safe-top / --safe-bottom / --safe-left / --safe-right (CSS px) on the page; re-applied on every page load. */
    private var safeAreaJs: String? = null

    fun setSafeArea(topPx: Float, bottomPx: Float, leftPx: Float, rightPx: Float) {
        val js = "(function(s){s.setProperty('--safe-top','${topPx}px');s.setProperty('--safe-bottom','${bottomPx}px');s.setProperty('--safe-left','${leftPx}px');s.setProperty('--safe-right','${rightPx}px');})(document.documentElement.style)"
        safeAreaJs = js
        main.post { webView?.evaluateJavascript(js, null) }
    }

    /** Set by the activity to handle `<input type=file>`. */
    var chromeClient: android.webkit.WebChromeClient? = null
        set(value) {
            field = value
            webView?.webChromeClient = value ?: android.webkit.WebChromeClient()
        }

    fun addListener(l: (WebPlayerState) -> Unit) { listeners += l; l(state) }
    fun removeListener(l: (WebPlayerState) -> Unit) { listeners -= l }

    /** Returns the WebView, creating it (and loading Beatlab) on first use. */
    @SuppressLint("SetJavaScriptEnabled")
    fun ensure(appContext: Context): WebView {
        webView?.let { return it }
        val ctx = MutableContextWrapper(appContext.applicationContext)
        context = ctx
        val wv = WebView(ctx)
        wv.setBackgroundColor(0xFFF6F0E4.toInt())
        wv.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            databaseEnabled = true
            // Android Auto / headset buttons start playback without a tap.
            mediaPlaybackRequiresUserGesture = false
            setSupportMultipleWindows(false)
            userAgentString = "$userAgentString BeatlabAndroid/1"
        }
        wv.webViewClient = Client()
        wv.webChromeClient = chromeClient ?: android.webkit.WebChromeClient()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            // Keep the renderer at important priority even when the screen is locked
            // or MainActivity is backgrounded, so playback & JS timers aren't frozen.
            wv.setRendererPriorityPolicy(WebView.RENDERER_PRIORITY_IMPORTANT, false)
        }

        if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
            WebViewCompat.addWebMessageListener(wv, "BeatlabAndroid", setOf(ORIGIN)) { _, message, sourceOrigin, isMainFrame, _ ->
                if (isMainFrame && sourceOrigin.toString().trimEnd('/') == ORIGIN) {
                    message.data?.let(::onBridgeMessage)
                }
            }
        }
        if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
            WebViewCompat.addDocumentStartJavaScript(wv, BRIDGE_JS, setOf(ORIGIN))
        }
        webView = wv
        wv.loadUrl("$ORIGIN/")
        return wv
    }

    fun attach(host: ViewGroup, activity: Context) {
        val wv = ensure(activity)
        context?.baseContext = activity
        if (wv.parent !== host) {
            (wv.parent as? ViewGroup)?.removeView(wv)
            host.addView(wv, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        }
    }

    fun detach(appContext: Context) {
        val wv = webView ?: return
        (wv.parent as? ViewGroup)?.removeView(wv)
        context?.baseContext = appContext.applicationContext
    }

    fun canGoBack() = webView?.canGoBack() == true
    fun goBack() { webView?.goBack() }

    // ---- Commands to the web player ---------------------------------------

    fun play() = run("window.__beatlabNative && __beatlabNative.command('play')")
    fun pause() = run("window.__beatlabNative && __beatlabNative.command('pause')")
    fun next() = run("window.__beatlabNative && __beatlabNative.command('nexttrack')")
    fun previous() = run("window.__beatlabNative && __beatlabNative.command('previoustrack')")
    fun toggleLike() = run("window.__beatlabNative && __beatlabNative.toggleLike()")
    fun seekTo(ms: Long) = run("window.__beatlabNative && __beatlabNative.command('seekto', ${ms / 1000.0})")

    /** Plays raw WebTrack JSON objects (from the API) starting at [index]. */
    fun playTracks(tracksJson: List<String>, index: Int) {
        val arr = JSONArray()
        tracksJson.forEach { arr.put(JSONObject(it)) }
        // Passed as a JSON string literal, so nothing in the data is executed.
        val literal = JSONObject.quote(arr.toString())
        run("window.__beatlabNative && __beatlabNative.playTracks($literal, $index)")
    }

    private fun run(js: String) {
        main.post {
            val wv = webView
            // A hidden page that sits paused is frozen by Chromium after a
            // minute or two (the playback log shows the freeze event, then
            // reports stopping entirely): a frozen page silently swallows
            // evaluateJavascript, so play presses from the car or headset did
            // nothing until the phone was unlocked and the page thawed. The
            // service stays awake the whole time — only the page is stuck.
            // If the page has gone quiet, reload it before sending: the web
            // player restores its queue and position, and the command queues
            // below and runs on the fresh page. While the page is alive it
            // reports every second (timer throttling in the background tops
            // out around 12 s), so the threshold only trips on a frozen page.
            if (wv != null && pageReady && state.reportedAt > 0) {
                val quietMs = System.currentTimeMillis() - state.reportedAt
                if (quietMs > STALE_PAGE_MS) {
                    PlaybackLog.log("web", "page quiet for ${quietMs / 1000}s; reloading so the command can run")
                    pageReady = false
                    wv.loadUrl("$ORIGIN/")
                }
            }
            if (wv == null || !pageReady) {
                pending += js
                // The car started the app while the phone had no network and
                // the page never loaded: try again now that it's wanted.
                if (wv != null && loadFailed) {
                    PlaybackLog.log("web", "page load had failed; reloading")
                    loadFailed = false
                    wv.loadUrl("$ORIGIN/")
                }
            } else {
                wv.evaluateJavascript(js, null)
            }
        }
    }

    // ---- Bridge -------------------------------------------------------------

    private fun onBridgeMessage(raw: String) {
        val msg = runCatching { JSONObject(raw) }.getOrNull() ?: return
        // Diagnostic lines from the page go straight to the playback log.
        msg.optString("log").takeIf { it.isNotEmpty() }?.let {
            PlaybackLog.log("web", it)
            return
        }
        if (!pageReady && msg.optBoolean("ready")) {
            pageReady = true
            loadFailed = false
            pending.forEach { webView?.evaluateJavascript(it, null) }
            pending.clear()
        }
        (msg.opt("light") as? Boolean)?.let { light ->
            if (light != pageLight) {
                pageLight = light
                onPageLightChanged?.invoke(light)
            }
        }
        val token = msg.optString("token")
        if (token != (Api.token.value ?: "")) Api.saveToken(token.ifEmpty { null })

        val s = msg.optJSONObject("state")
        val previous = state
        state = if (s == null) WebPlayerState(reportedAt = System.currentTimeMillis()) else WebPlayerState(
            title = s.optString("title"),
            artist = s.optString("artist"),
            album = s.optString("album"),
            artwork = s.optString("artwork"),
            trackId = s.optString("id"),
            liked = s.optBoolean("liked"),
            playing = !s.optBoolean("paused", true),
            buffering = s.optBoolean("buffering"),
            positionMs = (s.optDouble("position", 0.0) * 1000).toLong(),
            durationMs = (s.optDouble("duration", 0.0) * 1000).toLong(),
            reportedAt = System.currentTimeMillis(),
        )
        logTransition(previous, state)
        listeners.toList().forEach { it(state) }
    }

    /** Logs playback changes, and gaps in the page's once-a-second reports (a sign of frozen JS). */
    private fun logTransition(old: WebPlayerState, new: WebPlayerState) {
        if (old.reportedAt > 0 && new.reportedAt - old.reportedAt > 5000) {
            PlaybackLog.log("bridge", "no report from page for ${(new.reportedAt - old.reportedAt) / 1000}s")
        }
        if (old.trackId != new.trackId || old.title != new.title) {
            PlaybackLog.log("bridge", if (new.hasTrack) "track ${new.trackId.ifEmpty { "?" }} (${new.durationMs / 1000}s)" else "no track")
        }
        if (old.playing != new.playing || old.buffering != new.buffering) {
            PlaybackLog.log("bridge", "playing=${new.playing} buffering=${new.buffering} pos=${new.positionMs / 1000}s")
        }
    }

    private class Client : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            val url = request.url
            if ("${url.scheme}://${url.host}" == ORIGIN) return false
            openExternal?.invoke(url)
            return true
        }

        override fun onPageStarted(view: WebView, url: String?, favicon: android.graphics.Bitmap?) {
            pageReady = false
            loadFailed = false
        }

        override fun onReceivedError(view: WebView, request: WebResourceRequest, error: android.webkit.WebResourceError) {
            if (!request.isForMainFrame) return
            loadFailed = true
            PlaybackLog.log("web", "page load failed: ${error.errorCode} ${error.description}")
        }

        override fun onPageCommitVisible(view: WebView, url: String?) {
            safeAreaJs?.let { view.evaluateJavascript(it, null) }
        }

        override fun onPageFinished(view: WebView, url: String?) {
            safeAreaJs?.let { view.evaluateJavascript(it, null) }
        }
    }


    /**
     * Injected before the web player loads. It captures the player's Media
     * Session handlers so native controls can call them, and reports the
     * player state (and session token, for Android Auto browsing) once a second
     * and whenever playback changes.
     */
    private val BRIDGE_JS = """
(function () {
  if (window.__beatlabNative || location.origin !== '$ORIGIN') return;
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
        buffering: !a.paused && a.readyState < 3,
        // The page's song clock when it has one: streams reopened mid-song
        // restart the <audio> clock at their start offset.
        position: cur && isFinite(cur.positionSec) ? cur.positionSec : (isFinite(a.currentTime) ? a.currentTime : 0),
        duration: cur && isFinite(cur.durationSec) && cur.durationSec > 0 ? cur.durationSec : (isFinite(a.duration) ? a.duration : 0)
      };
    } catch (e) { return null; }
  }
  // Whether the page's theme-color (any CSS colour) is light, for the
  // status/nav bar icon colour. Null when unknown.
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
      var rgb = (getComputedStyle(probe).color.match(/[\d.]+/g) || []).map(Number);
      probe.remove();
      lastTheme = color;
      lastLight = rgb.length >= 3 ? (0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2]) > 160 : null;
      return lastLight;
    } catch (e) { return null; }
  }
  function report() {
    var token = '';
    try { token = localStorage.getItem('beatlab_token') || ''; } catch (e) {}
    var ready = !!(window.BeatlabNative || document.readyState === 'complete');
    try { BeatlabAndroid.postMessage(JSON.stringify({ ready: ready, state: read(), token: token, light: pageLight() })); } catch (e) {}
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
    }
  };
  ['play', 'pause', 'ended', 'seeked', 'loadedmetadata', 'waiting', 'playing'].forEach(function (ev) {
    document.addEventListener(ev, report, true);
  });
  // ---- Diagnostics (playback log) ----
  function diag(m) {
    try { BeatlabAndroid.postMessage(JSON.stringify({ log: String(m).slice(0, 500) })); } catch (e) {}
  }
  function ainfo() {
    var a = audio();
    if (!a) return 'no-audio vis=' + document.visibilityState;
    var ahead = 0;
    try {
      for (var i = 0; i < a.buffered.length; i++) {
        if (a.buffered.start(i) <= a.currentTime + 0.5 && a.buffered.end(i) >= a.currentTime) ahead = a.buffered.end(i) - a.currentTime;
      }
    } catch (e) {}
    return 't=' + (a.currentTime || 0).toFixed(1) + '/' + (isFinite(a.duration) ? a.duration.toFixed(0) : '?') +
      ' rs=' + a.readyState + ' ns=' + a.networkState + ' ahead=' + ahead.toFixed(1) + 's paused=' + a.paused +
      ' vis=' + document.visibilityState + ' online=' + navigator.onLine;
  }
  ['loadstart', 'canplay', 'play', 'playing', 'pause', 'waiting', 'stalled', 'suspend', 'ended', 'emptied', 'abort', 'error'].forEach(function (ev) {
    document.addEventListener(ev, function (e) {
      if (!e.target || e.target.id !== 'audio-el') return;
      var extra = '';
      if (ev === 'error') {
        var err = e.target.error;
        extra = ' code=' + (err ? err.code + ' ' + (err.message || '') : '?');
      }
      diag('audio ' + ev + extra + ' ' + ainfo());
    }, true);
  });
  document.addEventListener('visibilitychange', function () { diag('visibility ' + document.visibilityState + ' ' + ainfo()); });
  document.addEventListener('freeze', function () { diag('page freeze ' + ainfo()); });
  document.addEventListener('resume', function () { diag('page resume ' + ainfo()); });
  window.addEventListener('online', function () { diag('online'); });
  window.addEventListener('offline', function () { diag('offline'); });
  ['warn', 'error'].forEach(function (level) {
    var orig = console[level];
    console[level] = function () {
      try {
        var parts = [];
        for (var i = 0; i < arguments.length; i++) {
          var x = arguments[i];
          parts.push(x instanceof Error ? (x.name + ': ' + x.message) : (typeof x === 'object' ? (function () { try { return JSON.stringify(x); } catch (e) { return String(x); } })() : String(x)));
        }
        diag('console.' + level + ' ' + parts.join(' '));
      } catch (e) {}
      return orig.apply(console, arguments);
    };
  });
  diag('page start ' + location.pathname);

  var lastTick = Date.now(), ticks = 0;
  setInterval(function () {
    var now = Date.now(), gap = now - lastTick;
    lastTick = now;
    if (gap > 4000) diag('js timers paused for ' + (gap / 1000).toFixed(1) + 's ' + ainfo());
    if (++ticks % 15 === 0 && audio() && !audio().paused) diag('hb ' + ainfo());
    report();
  }, 1000);
  document.addEventListener('DOMContentLoaded', report);
  window.addEventListener('load', report);
})();
""".trimIndent()
}
