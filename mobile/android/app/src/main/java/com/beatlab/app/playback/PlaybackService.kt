package com.beatlab.app.playback

import android.app.PendingIntent
import android.content.Intent
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.session.LibraryResult
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.MediaSession
import com.beatlab.app.data.Api
import com.beatlab.app.ui.MainActivity
import com.google.common.collect.ImmutableList
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.guava.future
import kotlinx.coroutines.launch

/**
 * Hosts the ExoPlayer and exposes the browse tree to the phone UI, the
 * notification / lock screen, Bluetooth controls and Android Auto.
 */
class PlaybackService : MediaLibraryService() {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private lateinit var player: ExoPlayer
    private var session: MediaLibrarySession? = null
    private var radioLoading = false
    private var lastTrackId: String? = null
    private var lastTrackStartedAtMs = 0L

    override fun onCreate() {
        super.onCreate()
        Api.init(this)

        val httpFactory = OkHttpDataSource.Factory(Api.http)
        val dataSourceFactory = DefaultDataSource.Factory(this, httpFactory)
        player = ExoPlayer.Builder(this)
            .setMediaSourceFactory(DefaultMediaSourceFactory(dataSourceFactory))
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(C.USAGE_MEDIA)
                    .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
                    .build(),
                /* handleAudioFocus = */ true,
            )
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_NETWORK)
            .build()
        player.addListener(listener)

        val openApp = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        session = MediaLibrarySession.Builder(this, player, callback)
            .setSessionActivity(openApp)
            .build()
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo) = session

    override fun onTaskRemoved(rootIntent: Intent?) {
        if (!player.playWhenReady || player.mediaItemCount == 0) stopSelf()
    }

    override fun onDestroy() {
        scope.cancel()
        session?.release()
        player.release()
        session = null
        super.onDestroy()
    }

    // ---- Listening events & endless radio ----------------------------------

    private val listener = object : Player.Listener {
        override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
            val now = System.currentTimeMillis()
            lastTrackId?.let { prev ->
                val listenedMs = now - lastTrackStartedAtMs
                when {
                    reason == Player.MEDIA_ITEM_TRANSITION_REASON_AUTO ->
                        scope.launch { Api.event(prev, "complete") }
                    reason == Player.MEDIA_ITEM_TRANSITION_REASON_SEEK && listenedMs < 30_000 ->
                        scope.launch { Api.event(prev, "skip") }
                }
            }
            val id = Catalog.trackIdOf(mediaItem)
            lastTrackId = id
            lastTrackStartedAtMs = now
            if (id != null) scope.launch { Api.event(id, "play") }
            maybeExtendWithRadio()
        }
    }

    /** When the queue is about to run out, append radio picks seeded by the current song. */
    private fun maybeExtendWithRadio() {
        if (radioLoading || player.mediaItemCount == 0) return
        if (player.mediaItemCount - player.currentMediaItemIndex > 2) return
        val seed = Catalog.trackIdOf(player.currentMediaItem) ?: return
        radioLoading = true
        scope.launch {
            try {
                val queued = (0 until player.mediaItemCount).mapNotNull { Catalog.trackIdOf(player.getMediaItemAt(it)) }
                val next = Api.radio(seed, queued).filter { it.id !in queued }
                Catalog.append("radio", next)
                player.addMediaItems(next.map { Catalog.playable("radio", it) })
            } catch (_: Exception) {
                // Radio is best-effort; playback just stops at the end of the queue.
            } finally {
                radioLoading = false
            }
        }
    }

    // ---- Library callback (phone UI + Android Auto) -------------------------

    private val callback = object : MediaLibrarySession.Callback {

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
            return Futures.immediateFuture(LibraryResult.ofItem(root, params))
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
            val key = Catalog.searchKey(query)
            val count = runCatching { Catalog.tracks(key, refresh = true).size }.getOrDefault(0)
            session.notifySearchResultChanged(browser, query, count, params)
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
            val key = Catalog.searchKey(query)
            val tracks = runCatching { Catalog.tracks(key) }.getOrDefault(emptyList())
            val items = tracks.drop(page * pageSize).take(pageSize).map { Catalog.playable(key, it) }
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
