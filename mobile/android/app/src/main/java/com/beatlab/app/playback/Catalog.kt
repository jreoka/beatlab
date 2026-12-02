package com.beatlab.app.playback

import android.net.Uri
import android.os.Bundle
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.session.MediaConstants
import com.beatlab.app.BuildConfig
import com.beatlab.app.api.Api
import com.beatlab.app.api.Collection
import com.beatlab.app.api.CollectionKind
import com.beatlab.app.api.Track
import java.util.concurrent.ConcurrentHashMap

/**
 * The browse tree shared by the phone UI and Android Auto, plus a cache of the
 * track lists behind it.
 *
 * Media IDs (fields separated by '\n', which never occurs in server ids):
 *   "root", "home", "library", "mixes", "made", "playlists", "albums", "artists"
 *   list keys: "quick", "recent", "trending", "liked", "librecent", "radio",
 *              "c\n<KIND>\n<id>" (playlist/album/artist), "s\n<query>" (search)
 *   playable:  "t\n<listKey>\n<trackId>"
 */
object Catalog {
    const val ROOT = "root"
    const val SEP = "\n"

    private val lists = ConcurrentHashMap<String, List<Track>>()
    private val tracksById = ConcurrentHashMap<String, Track>()

    fun collectionKey(c: Collection) = "c$SEP${c.kind.name}$SEP${c.id}"
    fun searchKey(q: String) = "s$SEP$q"
    fun trackMediaId(listKey: String, t: Track) = "t$SEP$listKey$SEP${t.id}"

    fun put(listKey: String, tracks: List<Track>) {
        lists[listKey] = tracks
        tracks.forEach { tracksById[it.id] = it }
    }

    fun append(listKey: String, tracks: List<Track>) = put(listKey, lists[listKey].orEmpty() + tracks)

    fun cachedTrack(id: String): Track? = tracksById[id]

    // ---- Android Auto presentation ----------------------------------------
    // Hints on a browsable item say how its *children* are drawn: artwork
    // grids for albums/mixes/playlists, plain lists for songs and categories.

    private const val LIST = MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM
    private const val GRID = MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_GRID_ITEM

    private fun style(browsable: Int, playable: Int = LIST) = Bundle().apply {
        putInt(MediaConstants.EXTRAS_KEY_CONTENT_STYLE_BROWSABLE, browsable)
        putInt(MediaConstants.EXTRAS_KEY_CONTENT_STYLE_PLAYABLE, playable)
    }

    /** Root-level defaults (returned with the library root). */
    fun rootStyle(): Bundle = style(GRID)

    private fun Bundle.group(title: String?) = apply {
        if (title != null) putString(MediaConstants.EXTRAS_KEY_CONTENT_STYLE_GROUP_TITLE, title)
    }

    private fun icon(name: String): Uri =
        Uri.parse("android.resource://${BuildConfig.APPLICATION_ID}/drawable/$name")

    /** Returns (listKey, trackId) for a playable media id, or null. */
    fun parseTrackId(mediaId: String): Pair<String, String>? {
        if (!mediaId.startsWith("t$SEP")) return null
        val rest = mediaId.removePrefix("t$SEP")
        val cut = rest.lastIndexOf(SEP)
        if (cut < 0) return null
        return rest.substring(0, cut) to rest.substring(cut + 1)
    }

    /** Loads (or returns cached) tracks for a list key. */
    suspend fun tracks(listKey: String, refresh: Boolean = false): List<Track> {
        if (!refresh) lists[listKey]?.let { return it }
        val loaded: List<Track> = when {
            listKey in setOf("quick", "recent", "trending") -> {
                val h = Api.home()
                put("quick", h.quickPicks); put("recent", h.recent); put("trending", h.trending)
                lists[listKey].orEmpty()
            }
            listKey in setOf("liked", "librecent") -> {
                val l = Api.library()
                put("liked", l.liked); put("librecent", l.recent)
                lists[listKey].orEmpty()
            }
            listKey.startsWith("c$SEP") -> {
                val (_, kind, id) = listKey.split(SEP, limit = 3)
                Api.collection(CollectionKind.valueOf(kind), id).tracks
            }
            listKey.startsWith("s$SEP") -> Api.search(listKey.removePrefix("s$SEP")).tracks
            else -> emptyList()
        }
        put(listKey, loaded)
        return loaded
    }

    // ---- Browse tree --------------------------------------------------------

    suspend fun children(parentId: String): List<MediaItem> = when (parentId) {
        // Shown by Android Auto as tabs.
        ROOT -> listOf(
            folder("home", "Home", style(GRID), icon("ic_tab_home")),
            folder("mixes", "Mixes", style(GRID), icon("ic_tab_mixes")),
            folder("library", "Library", style(LIST), icon("ic_tab_library")),
        )
        "home" -> {
            val h = Api.home()
            put("quick", h.quickPicks); put("recent", h.recent); put("trending", h.trending)
            buildList {
                if (h.quickPicks.isNotEmpty()) add(listFolder("quick", "Quick picks", h.quickPicks, "For you"))
                if (h.recent.isNotEmpty()) add(listFolder("recent", "Recently played", h.recent, "For you"))
                if (h.trending.isNotEmpty()) add(listFolder("trending", "Trending", h.trending, "For you"))
                addAll(h.albums.take(12).map { collectionItem(it, "Popular albums") })
            }
        }
        "mixes" -> {
            val h = Api.home()
            (h.mixedForYou + h.madeForYou).map(::collectionItem)
        }
        "library" -> {
            val l = Api.library()
            put("liked", l.liked); put("librecent", l.recent)
            listOf(
                listFolder("liked", "Liked songs", l.liked),
                folder("playlists", "Playlists", style(GRID)),
                folder("albums", "Albums", style(GRID)),
                folder("artists", "Artists", style(GRID)),
            )
        }
        "playlists" -> Api.library().playlists.map(::collectionItem)
        "albums" -> Api.library().albums.map(::collectionItem)
        "artists" -> Api.library().artists.map(::collectionItem)
        else -> {
            // A track list: either a named list or a collection.
            tracks(parentId, refresh = true).map { playable(parentId, it) }
        }
    }

    private fun folder(id: String, title: String, children: Bundle, art: Uri? = null) = MediaItem.Builder()
        .setMediaId(id)
        .setMediaMetadata(
            MediaMetadata.Builder()
                .setTitle(title)
                .setIsBrowsable(true)
                .setIsPlayable(false)
                .setMediaType(MediaMetadata.MEDIA_TYPE_FOLDER_MIXED)
                .setExtras(children)
                .apply { if (art != null) setArtworkUri(art) }
                .build()
        ).build()

    private fun listFolder(key: String, title: String, tracks: List<Track>, group: String? = null) = MediaItem.Builder()
        .setMediaId(key)
        .setMediaMetadata(
            MediaMetadata.Builder()
                .setTitle(title)
                .setSubtitle(if (tracks.size == 1) "1 song" else "${tracks.size} songs")
                .setIsBrowsable(true)
                .setIsPlayable(false)
                .setMediaType(MediaMetadata.MEDIA_TYPE_PLAYLIST)
                .setExtras(style(LIST).group(group))
                .setArtworkUri(tracks.firstOrNull()?.let { ArtworkProvider.uriFor(it.coverUrl) })
                .build()
        ).build()

    fun collectionItem(c: Collection, group: String? = null) = MediaItem.Builder()
        .setMediaId(collectionKey(c))
        .setMediaMetadata(
            MediaMetadata.Builder()
                .setTitle(c.title)
                .setSubtitle(c.subtitle)
                .setIsBrowsable(true)
                .setIsPlayable(false)
                .setMediaType(
                    when (c.kind) {
                        CollectionKind.ALBUM -> MediaMetadata.MEDIA_TYPE_ALBUM
                        CollectionKind.ARTIST -> MediaMetadata.MEDIA_TYPE_ARTIST
                        CollectionKind.PLAYLIST -> MediaMetadata.MEDIA_TYPE_PLAYLIST
                    }
                )
                .setArtworkUri(ArtworkProvider.uriFor(c.coverUrls.ifEmpty { listOf(c.coverUrl) }))
                .setExtras(style(LIST).group(group))
                .build()
        ).build()

    /**
     * Runs a search and returns songs, albums and artists as one list,
     * grouped under headers (Android Auto search results).
     */
    suspend fun search(query: String): List<MediaItem> {
        val key = searchKey(query)
        val r = Api.search(query)
        put(key, r.tracks)
        return r.tracks.map { playable(key, it, "Songs") } +
            r.albums.map { collectionItem(it, "Albums") } +
            r.artists.map { collectionItem(it, "Artists") }
    }

    fun playable(listKey: String, t: Track, group: String? = null): MediaItem = MediaItem.Builder()
        .setMediaId(trackMediaId(listKey, t))
        .setMediaMetadata(
            MediaMetadata.Builder()
                .setTitle(t.title)
                .setArtist(t.artist)
                .setAlbumTitle(t.album)
                .setIsBrowsable(false)
                .setIsPlayable(true)
                .setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC)
                .setDurationMs(if (t.duration > 0) t.duration * 1000L else null)
                .setArtworkUri(ArtworkProvider.uriFor(t.coverUrl))
                .setExtras(Bundle().apply { putString("trackId", t.id) }.group(group))
                .build()
        ).build()

    fun trackIdOf(item: MediaItem?): String? =
        item?.mediaMetadata?.extras?.getString("trackId") ?: item?.mediaId?.let { parseTrackId(it)?.second }
}
