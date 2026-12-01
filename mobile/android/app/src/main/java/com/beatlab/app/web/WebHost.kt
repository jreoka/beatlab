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
    private val main = Handler(Looper.getMainLooper())

    private var context: MutableContextWrapper? = null
    private var webView: WebView? = null
    private var pageReady = false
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

    /** Sets --safe-top / --safe-bottom (CSS px) on the page; re-applied on every page load. */
    private var safeAreaJs: String? = null

    fun setSafeArea(topPx: Float, bottomPx: Float) {
        val js = "(function(s){s.setProperty('--safe-top','${topPx}px');s.setProperty('--safe-bottom','${bottomPx}px');})(document.documentElement.style)"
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
        wv.setBackgroundColor(0xFF0B0B0D.toInt())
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
            if (wv == null || !pageReady) pending += js else wv.evaluateJavascript(js, null)
        }
    }

    // ---- Bridge -------------------------------------------------------------

    private fun onBridgeMessage(raw: String) {
        val msg = runCatching { JSONObject(raw) }.getOrNull() ?: return
        if (!pageReady) {
            pageReady = true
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
        listeners.toList().forEach { it(state) }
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
      var md = navigator.mediaSession && navigator.mediaSession.metadata;
      var a = audio();
      if (!md || !md.title || !a) return null;
      var api = window.BeatlabNative, cur = api && api.current ? api.current() : null;
      var cover = document.getElementById('pb-cover');
      var art = cover && /^https:/.test(cover.src) && !/\/cover\/default/.test(cover.src) ? cover.src : '';
      return {
        title: md.title, artist: md.artist || '', album: md.album || '', artwork: art,
        id: cur ? String(cur.id || '') : '', liked: !!(cur && cur.liked),
        paused: !!(a.paused || a.ended),
        buffering: !a.paused && a.readyState < 3,
        position: isFinite(a.currentTime) ? a.currentTime : 0,
        duration: isFinite(a.duration) ? a.duration : 0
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
    try { BeatlabAndroid.postMessage(JSON.stringify({ state: read(), token: token, light: pageLight() })); } catch (e) {}
  }
  window.__beatlabNative = {
    command: function (action, arg) {
      var h = handlers[action], a = audio();
      if (action === 'seekto') {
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
  setInterval(report, 1000);
  document.addEventListener('DOMContentLoaded', report);
})();
""".trimIndent()
}
