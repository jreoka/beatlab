package com.beatlab.app.playback

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioManager
import android.os.Handler
import android.os.Looper
import androidx.core.content.ContextCompat
import com.beatlab.app.diag.PlaybackLog
import com.beatlab.app.web.WebHost

/**
 * Pauses the web player when headphones or Bluetooth/car audio disconnect
 * ("becoming noisy").
 *
 * This deliberately does NOT request audio focus. The WebView's own media
 * session already takes focus when the page starts playing (which is also what
 * switches Android Auto over to the phone), and it handles calls, ducking and
 * other apps itself. A second focus request from the app makes the two steal
 * focus from each other: the WebView pauses when we take focus, and we used to
 * pause the page when the WebView took it back, so every song stopped right
 * after it started.
 */
class BecomingNoisy(context: Context) {
    private val app = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private var registered = false

    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
                PlaybackLog.log("noisy", "audio becoming noisy: pause")
                WebHost.pause()
            }
        }
    }

    private val unregisterLater = Runnable { unregister() }

    /** Call when playback is requested or reported. */
    fun onPlaying() {
        main.removeCallbacks(unregisterLater)
        if (registered) return
        ContextCompat.registerReceiver(
            app, receiver, IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY), ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        registered = true
    }

    /** Called with every state report from the web player. */
    fun onWebState(playing: Boolean) {
        if (playing) {
            onPlaying()
        } else if (registered) {
            main.removeCallbacks(unregisterLater)
            // Not immediately: track changes and short buffering pauses report "paused".
            main.postDelayed(unregisterLater, UNREGISTER_DELAY_MS)
        }
    }

    fun release() = unregister()

    private fun unregister() {
        main.removeCallbacks(unregisterLater)
        if (!registered) return
        runCatching { app.unregisterReceiver(receiver) }
        registered = false
    }

    private companion object {
        const val UNREGISTER_DELAY_MS = 30_000L
    }
}
