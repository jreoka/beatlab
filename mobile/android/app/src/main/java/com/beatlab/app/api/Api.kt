package com.beatlab.app.api

import android.content.Context
import android.content.SharedPreferences
import com.beatlab.app.BuildConfig
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONArray
import org.json.JSONObject
import java.net.URLEncoder
import java.util.concurrent.TimeUnit

data class Track(
    val id: String,
    val title: String,
    val artist: String,
    val album: String,
    val albumId: String,
    val artistId: String,
    val duration: Int,
    val coverUrl: String,
    val isStarred: Boolean,
    /** The server's original WebTrack JSON, handed to the web player as-is. */
    val json: String,
)

enum class CollectionKind { PLAYLIST, ALBUM, ARTIST }

/** A browsable thing that contains tracks: playlist, mix, album or artist. */
data class Collection(
    val kind: CollectionKind,
    val id: String,
    val title: String,
    val subtitle: String,
    val coverUrl: String,
    /** Every candidate cover (mixes carry up to four); [coverUrl] is the first. */
    val coverUrls: List<String> = emptyList(),
)

data class Home(
    val quickPicks: List<Track>,
    val recent: List<Track>,
    val mixedForYou: List<Collection>,
    val madeForYou: List<Collection>,
    val trending: List<Track>,
    val albums: List<Collection>,
    val artists: List<Collection>,
)

data class Library(
    val playlists: List<Collection>,
    val liked: List<Track>,
    val recent: List<Track>,
    val albums: List<Collection>,
    val artists: List<Collection>,
)

data class SearchResults(
    val tracks: List<Track>,
    val albums: List<Collection>,
    val artists: List<Collection>,
)

data class TrackList(val title: String, val subtitle: String, val coverUrl: String, val tracks: List<Track>)

class ApiException(val code: Int, message: String) : Exception(message)

/**
 * Read-only client for the Beatlab web API (`/api/web/...`), used for the
 * Android Auto browse tree. Auth is the bearer session token the web player
 * keeps in localStorage; [WebHost][com.beatlab.app.web.WebHost] copies it here.
 */
object Api {
    const val SERVER = BuildConfig.SERVER_URL
    private const val PREFS = "beatlab"

    private lateinit var prefs: SharedPreferences
    private val _token = MutableStateFlow<String?>(null)
    val token: StateFlow<String?> = _token

    val http: OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .build()

    fun init(context: Context) {
        if (::prefs.isInitialized) return
        prefs = context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        _token.value = prefs.getString("token", null)
    }

    val isSignedIn: Boolean get() = !_token.value.isNullOrEmpty()

    fun saveToken(token: String?) {
        prefs.edit().putString("token", token).apply()
        _token.value = token
    }

    fun absolute(url: String): String =
        if (url.isEmpty() || url.startsWith("http")) url else SERVER + url

    private fun enc(s: String) = URLEncoder.encode(s, "UTF-8").replace("+", "%20")

    // ---- HTTP ---------------------------------------------------------------

    private suspend fun call(path: String): JSONObject =
        withContext(Dispatchers.IO) {
            val builder = Request.Builder().url(SERVER + path).get()
            _token.value?.let { builder.header("Authorization", "Bearer $it") }
            http.newCall(builder.build()).execute().use { res ->
                val json = runCatching { JSONObject(res.body?.string().orEmpty()) }.getOrElse { JSONObject() }
                if (!res.isSuccessful) {
                    throw ApiException(res.code, json.optString("error").ifEmpty { "Request failed (${res.code})" })
                }
                json
            }
        }

    // ---- Browse -------------------------------------------------------------

    suspend fun home(): Home {
        val j = call("/api/web/home")
        return Home(
            quickPicks = tracks(j.optJSONArray("quickPicks")),
            recent = tracks(j.optJSONArray("recent")),
            mixedForYou = mixes(j.optJSONArray("mixedForYou")),
            madeForYou = playlists(j.optJSONArray("madeForYou")),
            trending = tracks(j.optJSONArray("trending")),
            albums = albums(j.optJSONArray("albums")),
            artists = artists(j.optJSONArray("artists")),
        )
    }

    suspend fun library(): Library {
        val j = call("/api/web/library")
        return Library(
            playlists = playlists(j.optJSONArray("playlists")),
            liked = tracks(j.optJSONArray("likedTracks")),
            recent = tracks(j.optJSONArray("recentTracks")),
            albums = albums(j.optJSONArray("savedAlbums")),
            artists = artists(j.optJSONArray("followedArtists")),
        )
    }

    suspend fun search(q: String): SearchResults {
        val j = call("/api/web/search?q=${enc(q)}")
        return SearchResults(
            tracks = tracks(j.optJSONArray("tracks")),
            albums = albums(j.optJSONArray("albums")),
            artists = artists(j.optJSONArray("artists")),
        )
    }

    suspend fun collection(kind: CollectionKind, id: String): TrackList = when (kind) {
        CollectionKind.PLAYLIST -> {
            val j = call("/api/web/playlist/${enc(id)}")
            val p = j.optJSONObject("playlist") ?: JSONObject()
            TrackList(p.optString("name"), p.optString("ownerName"), absolute(p.optString("coverUrl")), tracks(j.optJSONArray("tracks")))
        }
        CollectionKind.ALBUM -> {
            val j = call("/api/web/album/${enc(id)}")
            val a = j.optJSONObject("album") ?: JSONObject()
            TrackList(a.optString("name"), a.optString("artist"), absolute(a.optString("coverUrl")), tracks(j.optJSONArray("tracks")))
        }
        CollectionKind.ARTIST -> {
            val j = call("/api/web/artist/${enc(id)}")
            val a = j.optJSONObject("artist") ?: JSONObject()
            TrackList(a.optString("name"), "Top songs", absolute(a.optString("coverUrl")), tracks(j.optJSONArray("topTracks")))
        }
    }

    // ---- JSON mapping -------------------------------------------------------

    private inline fun <T> JSONArray?.mapObjects(f: (JSONObject) -> T?): List<T> {
        if (this == null) return emptyList()
        val out = ArrayList<T>(length())
        for (i in 0 until length()) optJSONObject(i)?.let(f)?.let(out::add)
        return out
    }

    fun tracks(a: JSONArray?): List<Track> = a.mapObjects { o ->
        val id = o.optString("id")
        if (id.isEmpty()) null else Track(
            id = id,
            title = o.optString("title"),
            artist = o.optString("artist"),
            album = o.optString("album"),
            albumId = o.optString("albumId"),
            artistId = o.optString("artistId"),
            duration = o.optInt("duration"),
            coverUrl = absolute(o.optString("coverUrl")),
            isStarred = o.optBoolean("isStarred"),
            json = o.toString(),
        )
    }

    private fun playlists(a: JSONArray?) = a.mapObjects { o ->
        Collection(CollectionKind.PLAYLIST, o.optString("id"), o.optString("name"),
            o.optString("comment").ifEmpty { "${o.optInt("trackCount")} songs" }, absolute(o.optString("coverUrl")))
    }

    private fun mixes(a: JSONArray?) = a.mapObjects { o ->
        val covers = o.optJSONArray("covers")
        val coverUrls = (0 until (covers?.length() ?: 0))
            .map { absolute(covers!!.optString(it)) }
            .filter { it.isNotEmpty() }
            .distinct()
        Collection(CollectionKind.PLAYLIST, o.optString("id"), o.optString("title"), o.optString("subtitle"),
            coverUrls.firstOrNull().orEmpty(), coverUrls)
    }

    private fun albums(a: JSONArray?) = a.mapObjects { o ->
        Collection(CollectionKind.ALBUM, o.optString("id"), o.optString("name"), o.optString("artist"), absolute(o.optString("coverUrl")))
    }

    private fun artists(a: JSONArray?) = a.mapObjects { o ->
        Collection(CollectionKind.ARTIST, o.optString("id"), o.optString("name"), "Artist", absolute(o.optString("coverUrl")))
    }
}
