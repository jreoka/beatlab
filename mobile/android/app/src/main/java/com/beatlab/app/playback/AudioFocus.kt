package com.beatlab.app.playback

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioManager
import android.os.Handler
import android.os.Looper
import androidx.core.content.ContextCompat
import androidx.media.AudioAttributesCompat
import androidx.media.AudioFocusRequestCompat
import androidx.media.AudioManagerCompat
import com.beatlab.app.diag.PlaybackLog
import com.beatlab.app.web.WebHost

/**
 * Audio focus for the web player. Android's WebView plays audio without
 * requesting focus. In the car, focus is what makes Android Auto switch the head
 * unit over to the phone's media, so without it playback can "run" (the progress
 * bar moves) while the car stays silent or on its previous source. Focus also
 * pauses Beatlab for calls and other music apps, and ducks it under navigation
 * prompts.
 *
 * Also pauses when headphones or Bluetooth audio disconnect ("becoming noisy").
 */
class AudioFocus(context: Context) {
    private val app = context.applicationContext
    private val am = app.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private val main = Handler(Looper.getMainLooper())

    private var held = false
    /** Paused for a call or similar; resume when focus comes back. */
    private var resumeOnGain = false
    private var noisyRegistered = false

    private val request = AudioFocusRequestCompat.Builder(AudioManagerCompat.AUDIOFOCUS_GAIN)
        .setAudioAttributes(
            AudioAttributesCompat.Builder()
                .setUsage(AudioAttributesCompat.USAGE_MEDIA)
                .setContentType(AudioAttributesCompat.CONTENT_TYPE_MUSIC)
                .build()
        )
        // Let the system lower our volume under navigation prompts instead of pausing.
        .setWillPauseWhenDucked(false)
        .setOnAudioFocusChangeListener(::onFocusChange, main)
        .build()

    private val abandonLater = Runnable { abandon() }

    private val noisy = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
                PlaybackLog.log("focus", "audio becoming noisy: pause")
                resumeOnGain = false
                WebHost.pause()
            }
        }
    }

    /** Call before starting playback. Returns false if Android refused (e.g. during a call). */
    fun request(): Boolean {
        main.removeCallbacks(abandonLater)
        if (!held) {
            val result = AudioManagerCompat.requestAudioFocus(am, request)
            held = result == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
            PlaybackLog.log("focus", "request -> ${if (held) "granted" else "refused ($result)"}")
        }
        registerNoisy()
        return held
    }

    /**
     * Called with every state report from the web player. Playback started in
     * the page itself (a tap in the app) takes focus too; a pause gives it up
     * after a while, unless it was a temporary loss we will resume from.
     */
    fun onWebState(playing: Boolean) {
        if (playing) {
            if (!held) request() else main.removeCallbacks(abandonLater)
        } else if (held && !resumeOnGain) {
            main.removeCallbacks(abandonLater)
            // Not immediately: track changes and short buffering pauses report "paused".
            main.postDelayed(abandonLater, ABANDON_DELAY_MS)
        }
    }

    private fun onFocusChange(change: Int) {
        PlaybackLog.log("focus", "change $change playing=${WebHost.state.playing}")
        when (change) {
            AudioManager.AUDIOFOCUS_GAIN -> {
                held = true
                if (resumeOnGain) {
                    resumeOnGain = false
                    WebHost.play()
                }
            }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                // Phone call, voice assistant: pause and pick up afterwards.
                if (WebHost.state.playing) {
                    resumeOnGain = true
                    WebHost.pause()
                }
            }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> {
                // The system ducks us automatically (setWillPauseWhenDucked(false)).
            }
            AudioManager.AUDIOFOCUS_LOSS -> {
                // Another app started playing music.
                held = false
                resumeOnGain = false
                unregisterNoisy()
                WebHost.pause()
            }
        }
    }

    fun abandon() {
        main.removeCallbacks(abandonLater)
        resumeOnGain = false
        unregisterNoisy()
        if (held) {
            AudioManagerCompat.abandonAudioFocusRequest(am, request)
            held = false
            PlaybackLog.log("focus", "abandoned")
        }
    }

    private fun registerNoisy() {
        if (noisyRegistered) return
        ContextCompat.registerReceiver(
            app, noisy, IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY), ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        noisyRegistered = true
    }

    private fun unregisterNoisy() {
        if (!noisyRegistered) return
        runCatching { app.unregisterReceiver(noisy) }
        noisyRegistered = false
    }

    private companion object {
        const val ABANDON_DELAY_MS = 30_000L
    }
}
