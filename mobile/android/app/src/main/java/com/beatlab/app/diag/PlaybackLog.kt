package com.beatlab.app.diag

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Build
import android.os.Process
import android.os.SystemClock
import androidx.core.content.ContextCompat
import java.io.File
import java.io.FileOutputStream
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.Executors

/**
 * A small on-disk timeline of what playback, the web player and Android were
 * doing, for tracking down music stopping in the background. It is written
 * line by line so it survives the process being frozen or killed, and the
 * user shares it from the launcher shortcut "Share playback log".
 * Only the recent past is kept (see MAX_BYTES / SHARE_CHARS) so a share
 * stays a few hundred lines instead of thousands.
 *
 * Nothing secret goes in here: no session token, no stream URLs.
 */
object PlaybackLog {
    private const val FILE = "playback-log.txt"
    private const val MAX_BYTES = 128 * 1024L
    private const val KEEP_BYTES = 64 * 1024
    /** What a share sends (characters): only the newest chunk, a few hundred lines. */
    private const val SHARE_CHARS = 30_000

    private val io = Executors.newSingleThreadExecutor { r -> Thread(r, "PlaybackLog").apply { isDaemon = true } }
    private val time = SimpleDateFormat("MM-dd HH:mm:ss.SSS", Locale.US)
    private var file: File? = null

    fun init(context: Context) {
        if (file != null) return
        val app = context.applicationContext
        file = File(app.filesDir, FILE)
        log("app", "process start pid=${Process.myPid()} sdk=${Build.VERSION.SDK_INT} device=${Build.MANUFACTURER} ${Build.MODEL} build=${Build.DISPLAY}")
        logExitReasons(app)
        ContextCompat.registerReceiver(app, object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                log("sys", when (i.action) {
                    Intent.ACTION_SCREEN_OFF -> "screen off"
                    Intent.ACTION_SCREEN_ON -> "screen on"
                    Intent.ACTION_USER_PRESENT -> "unlocked"
                    else -> i.action.orEmpty()
                })
            }
        }, IntentFilter().apply {
            addAction(Intent.ACTION_SCREEN_OFF)
            addAction(Intent.ACTION_SCREEN_ON)
            addAction(Intent.ACTION_USER_PRESENT)
        }, ContextCompat.RECEIVER_NOT_EXPORTED)
    }

    fun log(tag: String, message: String) {
        val line = "${synchronized(time) { time.format(Date()) }} +${SystemClock.elapsedRealtime() / 1000}s [$tag] ${scrub(message)}\n"
        io.execute {
            val f = file ?: return@execute
            runCatching {
                FileOutputStream(f, true).use { it.write(line.toByteArray()) }
                if (f.length() > MAX_BYTES) trim(f)
            }
        }
    }

    /** The newest part of the log, for sharing. */
    fun text(): String {
        val f = file ?: return ""
        return runCatching { io.submit<String> { if (f.exists()) f.readText() else "" }.get() }
            .getOrDefault("")
            .takeLast(SHARE_CHARS)
    }

    private fun trim(f: File) {
        val bytes = f.readBytes()
        var start = bytes.size - KEEP_BYTES
        while (start < bytes.size && bytes[start] != '\n'.code.toByte()) start++
        f.writeBytes(bytes.copyOfRange((start + 1).coerceAtMost(bytes.size), bytes.size))
    }

    private val tokenParam = Regex("(token=)[^&\\s\"']+")
    private fun scrub(s: String) = tokenParam.replace(s.replace('\n', ' '), "$1…").take(600)

    /** Why the previous runs of the app ended (Android 11+): killed, frozen, crashed, ANR, … */
    private fun logExitReasons(context: Context) {
        if (Build.VERSION.SDK_INT < 30) return
        val am = context.getSystemService(ActivityManager::class.java) ?: return
        val prefs = context.getSharedPreferences("playback_log", Context.MODE_PRIVATE)
        val seen = prefs.getLong("last_exit", 0L)
        val exits = runCatching { am.getHistoricalProcessExitReasons(context.packageName, 0, 8) }.getOrNull() ?: return
        val fresh = exits.filter { it.timestamp > seen }.sortedBy { it.timestamp }
        for (e in fresh) {
            log("exit", "${synchronized(time) { time.format(Date(e.timestamp)) }} process=${e.processName} " +
                "reason=${reasonName(e.reason)} sub=${subReason(e)} importance=${e.importance} " +
                "pss=${e.pss / 1024}MB desc=${e.description ?: "-"}")
        }
        fresh.maxOfOrNull { it.timestamp }?.let { prefs.edit().putLong("last_exit", it).apply() }
    }

    private fun subReason(e: ApplicationExitInfo): String =
        // getSubReason() is hidden; toString() carries it on most builds.
        Regex("subreason=([^ ]+)").find(e.toString())?.groupValues?.get(1) ?: "?"

    private fun reasonName(r: Int) = when (r) {
        ApplicationExitInfo.REASON_ANR -> "ANR"
        ApplicationExitInfo.REASON_CRASH -> "CRASH"
        ApplicationExitInfo.REASON_CRASH_NATIVE -> "CRASH_NATIVE"
        ApplicationExitInfo.REASON_DEPENDENCY_DIED -> "DEPENDENCY_DIED"
        ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE -> "EXCESSIVE_RESOURCE_USAGE"
        ApplicationExitInfo.REASON_EXIT_SELF -> "EXIT_SELF"
        ApplicationExitInfo.REASON_FREEZER -> "FREEZER"
        ApplicationExitInfo.REASON_INITIALIZATION_FAILURE -> "INITIALIZATION_FAILURE"
        ApplicationExitInfo.REASON_LOW_MEMORY -> "LOW_MEMORY"
        ApplicationExitInfo.REASON_OTHER -> "OTHER"
        ApplicationExitInfo.REASON_PACKAGE_STATE_CHANGE -> "PACKAGE_STATE_CHANGE"
        ApplicationExitInfo.REASON_PACKAGE_UPDATED -> "PACKAGE_UPDATED"
        ApplicationExitInfo.REASON_PERMISSION_CHANGE -> "PERMISSION_CHANGE"
        ApplicationExitInfo.REASON_SIGNALED -> "SIGNALED"
        ApplicationExitInfo.REASON_USER_REQUESTED -> "USER_REQUESTED"
        ApplicationExitInfo.REASON_USER_STOPPED -> "USER_STOPPED"
        else -> "UNKNOWN($r)"
    }
}
