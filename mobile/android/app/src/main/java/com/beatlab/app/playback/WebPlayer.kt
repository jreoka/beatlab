package com.beatlab.app.playback

import android.os.Handler
import android.os.Looper
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer
import androidx.media3.common.util.UnstableApi
import com.beatlab.app.diag.PlaybackLog
import com.beatlab.app.web.WebHost
import com.beatlab.app.web.WebPlayerState
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture

/**
 * A Media3 [Player] that doesn't play anything itself: it mirrors the web
 * player running in [WebHost] and forwards commands to it. The media
 * notification, lock screen, Bluetooth/headset buttons and Android Auto all
 * talk to this, so they control the same playback as the app's UI.
 *
 * The playlist exposed to controllers is [previous, current, next] so "skip"
 * buttons are always available; the web player owns the real queue.
 */
@UnstableApi
class WebPlayer : SimpleBasePlayer(Looper.getMainLooper()) {

    private var web = WebHost.state
    /** Optimistic play/pause until the web player confirms. */
    private var wantPlaying: Boolean? = null
    private val main = Handler(Looper.getMainLooper())

    /** Called just before playback is asked to start (the service starts watching for headphone/car disconnects here). */
    var onPlayRequested: (() -> Unit)? = null

    /** When the current play request was made, for [giveUpPlay]. */
    private var playRequestedAt = 0L

    /** Play was asked for and the page hasn't confirmed it yet. */
    val isStarting: Boolean get() = wantPlaying == true && !web.playing

    private val listener: (WebPlayerState) -> Unit = { s ->
        web = s
        if (wantPlaying == s.playing) {
            wantPlaying = null
            main.removeCallbacks(retryPlay)
            main.removeCallbacks(giveUpPlay)
        }
        invalidateState()
    }

    /**
     * Play was pressed but the page hasn't started yet (still loading after the
     * app was restarted in the background, or the stream is reconnecting): ask once more.
     */
    private val retryPlay = Runnable {
        if (wantPlaying == true && !web.playing && !web.buffering) {
            PlaybackLog.log("player", "play not confirmed by the page; asking again")
            WebHost.play()
        }
    }

    /**
     * Stop claiming to play if the page never confirmed. Otherwise the car and
     * lock screen keep moving the progress bar over silence.
     */
    private val giveUpPlay: Runnable = Runnable {
        // The page itself may still be loading (the app was started in the
        // background by the car): give that longer before giving up.
        val waited = System.currentTimeMillis() - playRequestedAt
        if (wantPlaying == true && !web.hasTrack && waited < LOAD_TIMEOUT_MS) {
            main.postDelayed(giveUpPlay, LOAD_TIMEOUT_MS - waited)
            return@Runnable
        }
        if (wantPlaying == true && !web.playing) {
            PlaybackLog.log("player", "page never started playing; showing paused")
            wantPlaying = null
            invalidateState()
        }
    }

    private fun expectPlaying() {
        playRequestedAt = System.currentTimeMillis()
        main.removeCallbacks(retryPlay)
        main.removeCallbacks(giveUpPlay)
        main.postDelayed(retryPlay, RETRY_PLAY_MS)
        main.postDelayed(giveUpPlay, GIVE_UP_PLAY_MS)
    }

    // Declared before `init`: addListener() calls back immediately and
    // getState() builds the playlist from these, so they must already exist
    // (two null uids would make the playlist invalid and crash).
    private val prevUid = Any()
    private val nextUid = Any()

    private val startingUid = Any()

    init {
        WebHost.addListener(listener)
    }

    /**
     * A controller (Android Auto, headset, lock screen) asked to play and the
     * service is about to work out what (which may need the network). Show
     * "playing / loading" right away instead of idle.
     *
     * This matters with the phone locked: Media3 only promotes the service to
     * a foreground service once the player says it is playing or buffering.
     * Until then a locked phone in Doze gives the app no network, so the page
     * could never load the song that would have reported "playing". Android
     * only allows that promotion for a short while after the button press, so
     * it has to happen now, not when the stream finally arrives.
     */
    fun prepareToPlay() {
        if (web.playing) return
        PlaybackLog.log("player", "play requested (page ${if (web.hasTrack) "has a track" else "not ready yet"})")
        wantPlaying = true
        onPlayRequested?.invoke()
        expectPlaying()
        invalidateState()
    }

    /** Clears the optimistic starting state if preparing to play failed before handing off. */
    fun cancelStarting() {
        if (wantPlaying != true) return
        playRequestedAt = 0
        main.removeCallbacks(retryPlay)
        main.removeCallbacks(giveUpPlay)
        wantPlaying = null
        invalidateState()
    }

    override fun getState(): State {
        val s = web
        val playing = wantPlaying ?: s.playing
        val commands = Player.Commands.Builder()
            .addAll(
                COMMAND_PLAY_PAUSE,
                COMMAND_PREPARE,
                COMMAND_STOP,
                COMMAND_SET_MEDIA_ITEM,
                COMMAND_CHANGE_MEDIA_ITEMS,
                COMMAND_GET_CURRENT_MEDIA_ITEM,
                COMMAND_GET_METADATA,
                COMMAND_RELEASE,
            )
            .apply {
                if (s.hasTrack) addAll(
                    COMMAND_SEEK_TO_NEXT,
                    COMMAND_SEEK_TO_NEXT_MEDIA_ITEM,
                    COMMAND_SEEK_TO_PREVIOUS,
                    COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM,
                    COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM,
                )
            }
            .build()

        val builder = State.Builder().setAvailableCommands(commands)
        if (!s.hasTrack && wantPlaying == true) {
            // Asked to play before the page has a track (still loading in the
            // background): a placeholder in "buffering", see [prepareToPlay].
            val metadata = MediaMetadata.Builder()
                .setTitle("Beatlab")
                .setArtist("Starting…")
                .setIsPlayable(true)
                .setIsBrowsable(false)
                .setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC)
                .build()
            val starting = MediaItemData.Builder(startingUid)
                .setMediaItem(MediaItem.Builder().setMediaId("starting").setMediaMetadata(metadata).build())
                .setMediaMetadata(metadata)
                .build()
            return builder
                .setPlaylist(listOf(starting))
                .setCurrentMediaItemIndex(0)
                .setPlaybackState(STATE_BUFFERING)
                .setPlayWhenReady(true, PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
                .build()
        }
        if (!s.hasTrack) {
            return builder
                .setPlaybackState(STATE_IDLE)
                .setPlayWhenReady(false, PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
                .build()
        }

        val metadata = MediaMetadata.Builder()
            .setTitle(s.title)
            .setArtist(s.artist)
            .setAlbumTitle(s.album)
            .setArtworkUri(ArtworkProvider.uriFor(s.artwork))
            .setIsPlayable(true)
            .setIsBrowsable(false)
            .setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC)
            .build()
        val current = MediaItemData.Builder("current:${s.title}\u0000${s.artist}")
            .setMediaItem(MediaItem.Builder().setMediaId("current").setMediaMetadata(metadata).build())
            .setMediaMetadata(metadata)
            .setDurationUs(if (s.durationMs > 0) s.durationMs * 1000 else C.TIME_UNSET)
            .setIsSeekable(s.durationMs > 0)
            .build()
        val placeholder = { uid: Any, id: String ->
            MediaItemData.Builder(uid).setMediaItem(MediaItem.Builder().setMediaId(id).build()).build()
        }

        // Position keeps moving between reports while playing.
        val elapsed = if (s.playing && !s.buffering) System.currentTimeMillis() - s.reportedAt else 0
        val position = (s.positionMs + elapsed).coerceAtMost(if (s.durationMs > 0) s.durationMs else Long.MAX_VALUE)
        // Asked to play but the page hasn't confirmed: show it as loading, so the
        // progress bar only moves once audio is really playing.
        val starting = playing && !s.playing

        return builder
            .setPlaylist(listOf(placeholder(prevUid, "previous"), current, placeholder(nextUid, "next")))
            .setCurrentMediaItemIndex(1)
            .setContentPositionMs(
                if (s.playing && !s.buffering) PositionSupplier.getExtrapolating(position, 1f)
                else PositionSupplier.getConstant(position)
            )
            .setPlaybackState(if (s.buffering || starting) STATE_BUFFERING else STATE_READY)
            .setPlayWhenReady(playing, PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
            .build()
    }

    override fun handleSetPlayWhenReady(playWhenReady: Boolean): ListenableFuture<*> {
        wantPlaying = playWhenReady
        if (playWhenReady) {
            onPlayRequested?.invoke()
            WebHost.play()
            expectPlaying()
        } else {
            playRequestedAt = 0
            main.removeCallbacks(retryPlay)
            main.removeCallbacks(giveUpPlay)
            WebHost.pause()
        }
        return Futures.immediateVoidFuture()
    }

    override fun handleSeek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int): ListenableFuture<*> {
        when {
            seekCommand == COMMAND_SEEK_TO_NEXT || seekCommand == COMMAND_SEEK_TO_NEXT_MEDIA_ITEM || mediaItemIndex == 2 ->
                WebHost.next()
            seekCommand == COMMAND_SEEK_TO_PREVIOUS || seekCommand == COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM || mediaItemIndex == 0 ->
                WebHost.previous()
            else -> WebHost.seekTo(positionMs.coerceAtLeast(0))
        }
        return Futures.immediateVoidFuture()
    }

    /** Android Auto / Assistant picked something to play: hand it to the web player. */
    override fun handleSetMediaItems(mediaItems: MutableList<MediaItem>, startIndex: Int, startPositionMs: Long): ListenableFuture<*> {
        val tracks = mediaItems.mapNotNull { item -> Catalog.trackIdOf(item)?.let(Catalog::cachedTrack) }
        if (tracks.isNotEmpty()) {
            val idx = if (startIndex in tracks.indices) startIndex else 0
            onPlayRequested?.invoke()
            WebHost.playTracks(tracks.map { it.json }, idx)
            wantPlaying = true
            playRequestedAt = System.currentTimeMillis()
            main.removeCallbacks(retryPlay)
            main.removeCallbacks(giveUpPlay)
            // Starting a new list takes longer (the stream has to resolve); no early retry.
            main.postDelayed(giveUpPlay, GIVE_UP_PLAY_MS * 2)
        }
        return Futures.immediateVoidFuture()
    }

    // The web player owns the queue; edits from controllers are ignored.
    override fun handleAddMediaItems(index: Int, mediaItems: MutableList<MediaItem>): ListenableFuture<*> =
        Futures.immediateVoidFuture()

    override fun handleRemoveMediaItems(fromIndex: Int, toIndex: Int): ListenableFuture<*> =
        Futures.immediateVoidFuture()

    override fun handleMoveMediaItems(fromIndex: Int, toIndex: Int, newIndex: Int): ListenableFuture<*> =
        Futures.immediateVoidFuture()

    override fun handleReplaceMediaItems(fromIndex: Int, toIndex: Int, mediaItems: MutableList<MediaItem>): ListenableFuture<*> =
        Futures.immediateVoidFuture()

    override fun handlePrepare(): ListenableFuture<*> = Futures.immediateVoidFuture()

    override fun handleStop(): ListenableFuture<*> {
        WebHost.pause()
        return Futures.immediateVoidFuture()
    }

    override fun handleRelease(): ListenableFuture<*> {
        main.removeCallbacksAndMessages(null)
        WebHost.removeListener(listener)
        return Futures.immediateVoidFuture()
    }

    private companion object {
        const val RETRY_PLAY_MS = 4_000L
        const val GIVE_UP_PLAY_MS = 12_000L
        /** How long play may wait for the page itself to load before showing paused. */
        const val LOAD_TIMEOUT_MS = 60_000L
    }
}
