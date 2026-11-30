package com.beatlab.app.ui

import android.content.ComponentName
import android.content.Context
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.beatlab.app.data.Track
import com.beatlab.app.playback.Catalog
import com.beatlab.app.playback.PlaybackService
import com.google.common.util.concurrent.MoreExecutors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

data class NowPlaying(
    val mediaId: String = "",
    val trackId: String? = null,
    val title: String = "",
    val artist: String = "",
    val artworkUri: android.net.Uri? = null,
    val isPlaying: Boolean = false,
    val positionMs: Long = 0,
    val durationMs: Long = 0,
    val hasNext: Boolean = false,
    val hasPrevious: Boolean = false,
)

/** Connects the UI to [PlaybackService] through a Media3 controller. */
class PlayerConnection(context: Context) {
    private val scope = CoroutineScope(Dispatchers.Main)
    private var controller: MediaController? = null
    private var ticker: Job? = null
    private val _state = MutableStateFlow(NowPlaying())
    val state: StateFlow<NowPlaying> = _state

    init {
        val token = SessionToken(context, ComponentName(context, PlaybackService::class.java))
        val future = MediaController.Builder(context, token).buildAsync()
        future.addListener({
            controller = future.get().also { c ->
                c.addListener(object : Player.Listener {
                    override fun onEvents(player: Player, events: Player.Events) = refresh()
                })
            }
            refresh()
            ticker = scope.launch {
                while (isActive) { refresh(); delay(500) }
            }
        }, MoreExecutors.directExecutor())
    }

    private fun refresh() {
        val c = controller ?: return
        val item: MediaItem? = c.currentMediaItem
        val md: MediaMetadata = c.mediaMetadata
        _state.value = NowPlaying(
            mediaId = item?.mediaId.orEmpty(),
            trackId = Catalog.trackIdOf(item),
            title = md.title?.toString().orEmpty(),
            artist = md.artist?.toString().orEmpty(),
            artworkUri = md.artworkUri,
            isPlaying = c.isPlaying,
            positionMs = c.currentPosition.coerceAtLeast(0),
            durationMs = c.duration.takeIf { it > 0 } ?: 0,
            hasNext = c.hasNextMediaItem(),
            hasPrevious = c.hasPreviousMediaItem() || c.currentPosition > 3000,
        )
    }

    /** Queue [tracks] (cached under [listKey]) and start at [index]. */
    fun play(listKey: String, tracks: List<Track>, index: Int, shuffle: Boolean = false) {
        val c = controller ?: return
        if (tracks.isEmpty()) return
        Catalog.put(listKey, tracks)
        val start = if (shuffle) tracks.indices.random() else index
        c.shuffleModeEnabled = shuffle
        c.setMediaItems(listOf(MediaItem.Builder().setMediaId(Catalog.trackMediaId(listKey, tracks[start])).build()))
        c.prepare()
        c.play()
    }

    fun toggle() { controller?.let { if (it.isPlaying) it.pause() else it.play() } }
    fun next() { controller?.seekToNext() }
    fun previous() { controller?.seekToPrevious() }
    fun seekTo(ms: Long) { controller?.seekTo(ms) }
    fun stop() { controller?.run { stop(); clearMediaItems() } }

    fun release() {
        ticker?.cancel()
        controller?.release()
        controller = null
    }
}
