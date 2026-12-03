package com.beatlab.app.ui

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.ComponentName
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.beatlab.app.diag.PlaybackLog
import com.beatlab.app.playback.PlaybackService
import com.beatlab.app.web.WebHost
import com.google.common.util.concurrent.ListenableFuture

/**
 * Shows the Beatlab web player full screen. The WebView itself belongs to
 * [WebHost] so playback survives this activity being closed.
 */
class MainActivity : ComponentActivity() {
    private lateinit var container: FrameLayout
    private var controller: ListenableFuture<MediaController>? = null
    private var fileCallback: ValueCallback<Array<Uri>>? = null

    private val pickFiles = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        fileCallback?.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(result.resultCode, result.data))
        fileCallback = null
    }
    private val notifPermission = registerForActivityResult(ActivityResultContracts.RequestPermission()) {}

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        // No scrim behind the system bars: the page's own colours run to the edges.
        if (Build.VERSION.SDK_INT >= 29) {
            window.isStatusBarContrastEnforced = false
            window.isNavigationBarContrastEnforced = false
        }
        // Dark icons to start: the default (paper) theme is light. The page
        // reports its real theme as soon as it loads.
        val barIcons = WindowCompat.getInsetsController(window, window.decorView).apply {
            isAppearanceLightStatusBars = true
            isAppearanceLightNavigationBars = true
        }
        // Dark status/nav icons over a light page (light theme), light icons otherwise.
        WebHost.onPageLightChanged = { light ->
            barIcons.isAppearanceLightStatusBars = light
            barIcons.isAppearanceLightNavigationBars = light
        }

        container = FrameLayout(this).apply { setBackgroundColor(0xFFF6F0E4.toInt()) }
        // The web player draws behind the status and navigation bars and the
        // display cutout; their sizes go to the page as --safe-top /
        // --safe-bottom / --safe-left / --safe-right so the page pads its own
        // content while its colours reach every screen edge. (Padding the
        // view itself for a side cutout instead left a strip of this
        // container's paper background showing beside the app in landscape.)
        // Only the keyboard shrinks the view itself.
        ViewCompat.setOnApplyWindowInsetsListener(container) { v, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
            val ime = insets.getInsets(WindowInsetsCompat.Type.ime())
            val keyboard = ime.bottom > bars.bottom
            v.setPadding(0, 0, 0, if (keyboard) ime.bottom else 0)
            val density = resources.displayMetrics.density
            WebHost.setSafeArea(
                bars.top / density,
                if (keyboard) 0f else bars.bottom / density,
                bars.left / density,
                bars.right / density,
            )
            WindowInsetsCompat.CONSUMED
        }
        setContentView(container)

        WebHost.openExternal = { uri ->
            try {
                startActivity(Intent(Intent.ACTION_VIEW, uri))
            } catch (_: ActivityNotFoundException) {}
        }
        WebHost.chromeClient = object : WebChromeClient() {
            override fun onShowFileChooser(
                view: WebView,
                callback: ValueCallback<Array<Uri>>,
                params: FileChooserParams,
            ): Boolean {
                fileCallback?.onReceiveValue(null)
                fileCallback = callback
                return try {
                    pickFiles.launch(params.createIntent())
                    true
                } catch (_: ActivityNotFoundException) {
                    fileCallback = null
                    false
                }
            }
        }
        WebHost.attach(container, this)

        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                // Back navigates inside Beatlab; at the start it leaves the app
                // in the background so music keeps playing.
                if (WebHost.canGoBack()) WebHost.goBack() else moveTaskToBack(true)
            }
        })

        if (Build.VERSION.SDK_INT >= 33) notifPermission.launch(Manifest.permission.POST_NOTIFICATIONS)
        handleIntent(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleIntent(intent)
    }

    /** The launcher shortcut "Share playback log" opens the share sheet with the log. */
    private fun handleIntent(intent: Intent?) {
        if (intent?.action != ACTION_SHARE_LOG) return
        setIntent(Intent(this, MainActivity::class.java))
        PlaybackLog.log("app", "log shared")
        val send = Intent(Intent.ACTION_SEND)
            .setType("text/plain")
            .putExtra(Intent.EXTRA_SUBJECT, "Beatlab playback log")
            .putExtra(Intent.EXTRA_TEXT, PlaybackLog.text())
        try {
            startActivity(Intent.createChooser(send, "Share playback log"))
        } catch (_: ActivityNotFoundException) {}
    }

    override fun onResume() {
        super.onResume()
        PlaybackLog.log("ui", "activity resumed")
    }

    override fun onPause() {
        PlaybackLog.log("ui", "activity paused")
        super.onPause()
    }

    override fun onStart() {
        super.onStart()
        PlaybackLog.log("ui", "activity started")
        WebHost.attach(container, this)
        // Binding a controller keeps the playback service (and its media
        // notification) running alongside the UI.
        controller = MediaController.Builder(this, SessionToken(this, ComponentName(this, PlaybackService::class.java)))
            .buildAsync()
    }

    override fun onStop() {
        PlaybackLog.log("ui", "activity stopped playing=${WebHost.state.playing}")
        if (WebHost.state.playing || WebHost.state.buffering) {
            runCatching {
                ContextCompat.startForegroundService(this, Intent(this, PlaybackService::class.java))
            }
        }
        // Detach the WebView while the activity is stopped/locked so Android
        // doesn't treat the player's window as hidden and throttle JS/audio.
        WebHost.detach(applicationContext)
        controller?.let(MediaController::releaseFuture)
        controller = null
        super.onStop()
    }

    override fun onDestroy() {
        PlaybackLog.log("ui", "activity destroyed")
        WebHost.onPageLightChanged = null
        if (WebHost.chromeClient != null) WebHost.chromeClient = null
        WebHost.openExternal = null
        WebHost.detach(this)
        super.onDestroy()
    }

    companion object {
        const val ACTION_SHARE_LOG = "com.beatlab.app.SHARE_PLAYBACK_LOG"
    }
}
