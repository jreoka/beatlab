package com.beatlab.app.playback

import android.app.ActivityManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.ConnectivityManager
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.os.PowerManager
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.CommandButton
import androidx.media3.session.LibraryResult
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.MediaSession
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionResult
import com.beatlab.app.api.Api
import com.beatlab.app.diag.PlaybackLog
import com.beatlab.app.ui.MainActivity
import com.beatlab.app.web.WebHost
import com.beatlab.app.web.WebPlayerState
import com.google.common.collect.ImmutableList
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.guava.future
import kotlinx.coroutines.launch

/**
 * Exposes the web player (via [WebPlayer]) to the media notification, lock
 * screen, Bluetooth controls and Android Auto, and provides Android Auto's
 * browse tree and search from the Beatlab API.
 *
 * When Android Auto connects while the app isn't open, this starts the web
 * player in the background so playback works without touching the phone.
 */
@UnstableApi
class PlaybackService : MediaLibraryService() {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private lateinit var player: WebPlayer
    private lateinit var noisy: BecomingNoisy
    private var session: MediaLibrarySession? = null
    private var wakeLock: PowerManager.WakeLock? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private var lockReleaseJob: Job? = null

    /** Heart button (notification, lock screen, Android Auto): like / unlike the current song. */
    private val likeCommand = SessionCommand(ACTION_LIKE, Bundle.EMPTY)
    private var shownLike: Pair<String, Boolean>? = null
    /** Optimistic like state for [trackId] until the web player confirms it. */
    private var pendingLike: Pair<String, Boolean>? = null

    private val stateListener: (WebPlayerState) -> Unit = { s ->
        if (pendingLike?.let { it.first != s.trackId || it.second == s.liked } == true) pendingLike = null
        updateButtons(s)
        updateLocks(s.playing || s.buffering || player.isStarting)
        noisy.onWebState(s.playing || s.buffering)
    }

    /** Last search's results, so Android Auto's count + page calls hit the API once. */
    @Volatile private var lastSearch: Pair<String, List<MediaItem>>? = null

    override fun onCreate() {
        super.onCreate()
        PlaybackLog.init(this)
        PlaybackLog.log("svc", "service created")
        Api.init(this)
        initLocks()
        WebHost.ensure(this)
        noisy = BecomingNoisy(this)
        player = WebPlayer()
        player.onPlayRequested = {
            noisy.onPlaying()
            // Keep the CPU and Wi-Fi up while the page loads and the stream starts.
            updateLocks(true)
        }

        val openApp = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        session = MediaLibrarySession.Builder(this, player, callback)
            .setSessionActivity(openApp)
            .build()
        WebHost.addListener(stateListener)
        setListener(object : Listener {
            override fun onForegroundServiceStartNotAllowedException() {
                PlaybackLog.log("svc", "Android refused to start the foreground service")
            }
        })
        heartbeat()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        PlaybackLog.log("svc", "start command action=${intent?.action ?: "-"} foreground=${isPlaybackOngoing()}")
        return super.onStartCommand(intent, flags, startId)
    }

    /**
     * Every 15 s: how Android currently treats the app (process importance,
     * foreground service, network, doze) next to what the web player reports.
     * A gap between these lines means the whole app was frozen.
     */
    private fun heartbeat() {
        scope.launch {
            while (true) {
                logStatus()
                delay(15_000)
            }
        }
    }

    @Suppress("DEPRECATION")
    private fun logStatus() {
        val info = ActivityManager.RunningAppProcessInfo().also { ActivityManager.getMyMemoryState(it) }
        val am = getSystemService(ActivityManager::class.java)
        val pm = getSystemService(Context.POWER_SERVICE) as? PowerManager
        val cm = getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
        val net = runCatching { cm?.activeNetworkInfo }.getOrNull()
        val w = WebHost.state
        val age = if (w.reportedAt > 0) (System.currentTimeMillis() - w.reportedAt) / 1000 else -1
        PlaybackLog.log("svc",
            "importance=${info.importance} fgService=${isPlaybackOngoing()} wakeLock=${wakeLock?.isHeld} " +
            "net=${net?.typeName ?: "none"}/${net?.detailedState ?: "-"} " +
            "bgRestricted=${if (Build.VERSION.SDK_INT >= 28) am?.isBackgroundRestricted else "-"} " +
            "dataSaver=${cm?.restrictBackgroundStatus} " +
            "idle=${pm?.isDeviceIdleMode} powerSave=${pm?.isPowerSaveMode} interactive=${pm?.isInteractive} " +
            "batteryExempt=${pm?.isIgnoringBatteryOptimizations(packageName)} | " +
            "web playing=${w.playing} buffering=${w.buffering} pos=${w.positionMs / 1000}s lastReport=${age}s ago")
    }

    private fun updateButtons(s: WebPlayerState) {
        val liked = pendingLike?.takeIf { it.first == s.trackId }?.second ?: s.liked
        val key = if (s.hasTrack && s.trackId.isNotEmpty()) s.trackId to liked else null
        if (key == shownLike) return
        shownLike = key
        val buttons = if (key == null) emptyList() else listOf(
            CommandButton.Builder(if (liked) CommandButton.ICON_HEART_FILLED else CommandButton.ICON_HEART_UNFILLED)
                .setDisplayName(if (liked) "Remove from Liked Songs" else "Add to Liked Songs")
                .setSessionCommand(likeCommand)
                .build()
        )
        session?.setMediaButtonPreferences(buttons)
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo) = session

    override fun onTaskRemoved(rootIntent: Intent?) {
        PlaybackLog.log("svc", "task removed (app swiped away) playWhenReady=${player.playWhenReady}")
        // Keep playing in the background; stop the service only if idle.
        if (!player.playWhenReady) stopSelf()
    }

    @Suppress("DEPRECATION")
    private fun initLocks() {
        val pm = getSystemService(Context.POWER_SERVICE) as? PowerManager
        wakeLock = pm?.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "Beatlab:Playback")?.apply {
            setReferenceCounted(false)
        }
        val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
        val wifiMode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            WifiManager.WIFI_MODE_FULL_LOW_LATENCY
        } else {
            WifiManager.WIFI_MODE_FULL_HIGH_PERF
        }
        wifiLock = wm?.createWifiLock(wifiMode, "Beatlab:Playback")?.apply {
            setReferenceCounted(false)
        }
    }

    /**
     * Keeps CPU and Wi-Fi awake while the WebView is playing or buffering.
     * Delays release briefly so track transitions don't drop the locks.
     */
    private fun updateLocks(active: Boolean) {
        if (active) {
            lockReleaseJob?.cancel()
            lockReleaseJob = null
            if (wakeLock?.isHeld == false) {
                PlaybackLog.log("svc", "acquire wake/wifi locks")
                runCatching { wakeLock?.acquire() }
            }
            if (wifiLock?.isHeld == false) runCatching { wifiLock?.acquire() }
        } else if (lockReleaseJob == null && (wakeLock?.isHeld == true || wifiLock?.isHeld == true)) {
            lockReleaseJob = scope.launch {
                delay(5000)
                lockReleaseJob = null
                releaseLocks()
            }
        }
    }

    private fun releaseLocks() {
        lockReleaseJob?.cancel()
        lockReleaseJob = null
        if (wakeLock?.isHeld == true) PlaybackLog.log("svc", "release wake/wifi locks")
        if (wakeLock?.isHeld == true) runCatching { wakeLock?.release() }
        if (wifiLock?.isHeld == true) runCatching { wifiLock?.release() }
    }

    override fun onDestroy() {
        PlaybackLog.log("svc", "service destroyed")
        WebHost.removeListener(stateListener)
        noisy.release()
        releaseLocks()
        scope.cancel()
        session?.release()
        player.release()
        session = null
        super.onDestroy()
    }

    // ---- Library callback (phone UI + Android Auto) -------------------------

    private val callback = object : MediaLibrarySession.Callback {

        override fun onConnect(session: MediaSession, controller: MediaSession.ControllerInfo): MediaSession.ConnectionResult =
            MediaSession.ConnectionResult.AcceptedResultBuilder(session)
                .setAvailableSessionCommands(
                    MediaSession.ConnectionResult.DEFAULT_SESSION_AND_LIBRARY_COMMANDS.buildUpon().add(likeCommand).build()
                )
                .build()

        override fun onCustomCommand(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
            customCommand: SessionCommand,
            args: Bundle,
        ): ListenableFuture<SessionResult> {
            if (customCommand.customAction != ACTION_LIKE) {
                return Futures.immediateFuture(SessionResult(SessionResult.RESULT_ERROR_NOT_SUPPORTED))
            }
            val s = WebHost.state
            if (s.trackId.isEmpty()) return Futures.immediateFuture(SessionResult(SessionResult.RESULT_ERROR_INVALID_STATE))
            val current = pendingLike?.takeIf { it.first == s.trackId }?.second ?: s.liked
            pendingLike = s.trackId to !current
            updateButtons(s)
            WebHost.toggleLike()
            return Futures.immediateFuture(SessionResult(SessionResult.RESULT_SUCCESS))
        }

        /**
         * Play pressed (car, headset, system media controls) with nothing
         * loaded: pick up the listener's recently played songs.
         */
        override fun onPlaybackResumption(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
        ): ListenableFuture<MediaSession.MediaItemsWithStartPosition> = scope.future {
            // Before any network call: see WebPlayer.prepareToPlay.
            player.prepareToPlay()
            try {
                check(Api.isSignedIn) { "Not signed in" }
                val key = findResumableKey() ?: error("Nothing to resume")
                MediaSession.MediaItemsWithStartPosition(
                    Catalog.tracks(key).map { Catalog.playable(key, it) }, 0, C.TIME_UNSET,
                )
            } catch (t: Throwable) {
                player.cancelStarting()
                throw t
            }
        }

        private suspend fun findResumableKey(): String? {
            val keys = listOf("librecent", "quick")
            // If the phone just left Doze via foreground promotion, the network
            // can take a moment to come up; retry briefly before giving up.
            repeat(3) { attempt ->
                if (attempt > 0) delay(1_500)
                keys.firstOrNull {
                    runCatching { Catalog.tracks(it, refresh = true) }.getOrDefault(emptyList()).isNotEmpty()
                }?.let { return it }
            }
            return keys.firstOrNull {
                runCatching { Catalog.tracks(it, refresh = false) }.getOrDefault(emptyList()).isNotEmpty()
            }
        }

        override fun onGetLibraryRoot(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<MediaItem>> {
            val root = MediaItem.Builder()
                .setMediaId(Catalog.ROOT)
                .setMediaMetadata(
                    MediaMetadata.Builder()
                        .setTitle("Beatlab")
                        .setIsBrowsable(true)
                        .setIsPlayable(false)
                        .setMediaType(MediaMetadata.MEDIA_TYPE_FOLDER_MIXED)
                        .build()
                ).build()
            // Android Auto: albums, mixes and playlists as artwork grids, songs as lists.
            val rootParams = LibraryParams.Builder()
                .setOffline(params?.isOffline ?: false)
                .setRecent(params?.isRecent ?: false)
                .setSuggested(params?.isSuggested ?: false)
                .setExtras(Catalog.rootStyle())
                .build()
            return Futures.immediateFuture(LibraryResult.ofItem(root, rootParams))
        }

        override fun onGetChildren(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            parentId: String,
            page: Int,
            pageSize: Int,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> = scope.future {
            if (!Api.isSignedIn) {
                return@future LibraryResult.ofItemList(ImmutableList.of(signInPrompt()), params)
            }
            try {
                val all = Catalog.children(parentId)
                val from = (page * pageSize).coerceAtMost(all.size)
                val to = (from + pageSize).coerceAtMost(all.size)
                LibraryResult.ofItemList(ImmutableList.copyOf(all.subList(from, to)), params)
            } catch (e: Exception) {
                LibraryResult.ofError(LibraryResult.RESULT_ERROR_IO)
            }
        }

        override fun onGetItem(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            mediaId: String,
        ): ListenableFuture<LibraryResult<MediaItem>> = scope.future {
            val parsed = Catalog.parseTrackId(mediaId)
            val track = parsed?.let { Catalog.cachedTrack(it.second) }
            if (parsed != null && track != null) LibraryResult.ofItem(Catalog.playable(parsed.first, track), null)
            else LibraryResult.ofError(LibraryResult.RESULT_ERROR_BAD_VALUE)
        }

        override fun onSearch(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            query: String,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<Void>> = scope.future {
            val items = runCatching { Catalog.search(query) }.getOrDefault(emptyList())
            lastSearch = query to items
            session.notifySearchResultChanged(browser, query, items.size, params)
            LibraryResult.ofVoid()
        }

        override fun onGetSearchResult(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            query: String,
            page: Int,
            pageSize: Int,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> = scope.future {
            val all = lastSearch?.takeIf { it.first == query }?.second
                ?: runCatching { Catalog.search(query) }.getOrDefault(emptyList()).also { lastSearch = query to it }
            val items = all.drop(page * pageSize).take(pageSize)
            LibraryResult.ofItemList(ImmutableList.copyOf(items), params)
        }

        /**
         * Controllers (phone UI, Android Auto, Assistant) send media ids only; the
         * stream URI is resolved here. Picking one song from a list queues the
         * whole list starting at that song, like the web player.
         */
        override fun onSetMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: MutableList<MediaItem>,
            startIndex: Int,
            startPositionMs: Long,
        ): ListenableFuture<MediaSession.MediaItemsWithStartPosition> = scope.future {
            // Before any network call: see WebPlayer.prepareToPlay.
            player.prepareToPlay()
            val single = mediaItems.singleOrNull()
            val parsed = single?.let { Catalog.parseTrackId(it.mediaId) }
            val voiceQuery = single?.requestMetadata?.searchQuery
            when {
                parsed != null -> {
                    val (listKey, trackId) = parsed
                    val tracks = runCatching { Catalog.tracks(listKey) }.getOrDefault(emptyList())
                    val idx = tracks.indexOfFirst { it.id == trackId }
                    if (idx >= 0) {
                        MediaSession.MediaItemsWithStartPosition(
                            tracks.map { Catalog.playable(listKey, it) }, idx, startPositionMs,
                        )
                    } else {
                        MediaSession.MediaItemsWithStartPosition(resolve(mediaItems), 0, startPositionMs)
                    }
                }
                !voiceQuery.isNullOrBlank() -> {
                    // "Hey Google, play <x> on Beatlab"
                    val key = Catalog.searchKey(voiceQuery)
                    val tracks = runCatching { Catalog.tracks(key, refresh = true) }.getOrDefault(emptyList())
                    MediaSession.MediaItemsWithStartPosition(tracks.map { Catalog.playable(key, it) }, 0, C.TIME_UNSET)
                }
                single != null && single.mediaId.isNotEmpty() && Catalog.parseTrackId(single.mediaId) == null -> {
                    // A browsable list was chosen to play (e.g. "play" on a playlist).
                    val tracks = runCatching { Catalog.tracks(single.mediaId) }.getOrDefault(emptyList())
                    MediaSession.MediaItemsWithStartPosition(tracks.map { Catalog.playable(single.mediaId, it) }, 0, C.TIME_UNSET)
                }
                else -> MediaSession.MediaItemsWithStartPosition(resolve(mediaItems), startIndex, startPositionMs)
            }
        }

        override fun onAddMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: MutableList<MediaItem>,
        ): ListenableFuture<MutableList<MediaItem>> = Futures.immediateFuture(resolve(mediaItems).toMutableList())

        private fun resolve(items: List<MediaItem>): List<MediaItem> = items.mapNotNull { item ->
            val (listKey, trackId) = Catalog.parseTrackId(item.mediaId) ?: return@mapNotNull null
            Catalog.cachedTrack(trackId)?.let { Catalog.playable(listKey, it) }
        }
    }

    private companion object {
        const val ACTION_LIKE = "com.beatlab.app.LIKE"
    }

    private fun signInPrompt() = MediaItem.Builder()
        .setMediaId("signin")
        .setMediaMetadata(
            MediaMetadata.Builder()
                .setTitle("Sign in to Beatlab")
                .setSubtitle("Open the Beatlab app on your phone to sign in")
                .setIsBrowsable(false)
                .setIsPlayable(false)
                .build()
        ).build()
}
