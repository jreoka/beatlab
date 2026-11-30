package com.beatlab.app.api

import android.content.Context
import android.content.SharedPreferences
import com.beatlab.app.BuildConfig
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject
import java.net.URLEncoder
import java.util.UUID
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
)

enum class CollectionKind { PLAYLIST, ALBUM, ARTIST }

/** A browsable thing that contains tracks: playlist, mix, album or artist. */
data class Collection(
    val kind: CollectionKind,
    val id: String,
    val title: String,
    val subtitle: String,
    val coverUrl: String,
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

sealed class SignInResult {
    data class Success(val username: String) : SignInResult()
    /** Captcha, 2FA, passkeys or account restore — handled by the web sign-in flow. */
    data class NeedsWeb(val reason: String) : SignInResult()
    data class Error(val message: String) : SignInResult()
}

class ApiException(val code: Int, message: String) : Exception(message)

/**
 * Thin client for the Beatlab web API (`/api/web/...`). Auth is the same bearer
 * session token the web player keeps in localStorage.
 */
object Api {
    const val SERVER = BuildConfig.SERVER_URL
    private const val PREFS = "beatlab"
    private val JSON = "application/json; charset=utf-8".toMediaType()

    private lateinit var prefs: SharedPreferences
    private val _token = MutableStateFlow<String?>(null)
    val token: StateFlow<String?> = _token
    val clientId: String by lazy {
        prefs.getString("client_id", null) ?: UUID.randomUUID().toString().also {
            prefs.edit().putString("client_id", it).apply()
        }
    }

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

    fun streamUrl(trackId: String): String =
        "$SERVER/api/web/stream/${enc(trackId)}?token=${enc(_token.value.orEmpty())}"

    private fun enc(s: String) = URLEncoder.encode(s, "UTF-8").replace("+", "%20")

    // ---- HTTP ---------------------------------------------------------------

    private suspend fun call(method: String, path: String, body: JSONObject? = null): JSONObject =
        withContext(Dispatchers.IO) {
            val builder = Request.Builder().url(SERVER + path)
            _token.value?.let { builder.header("Authorization", "Bearer $it") }
            when (method) {
                "GET" -> builder.get()
                else -> builder.method(method, (body ?: JSONObject()).toString().toRequestBody(JSON))
            }
            http.newCall(builder.build()).execute().use { res ->
                val text = res.body?.string().orEmpty()
                val json = runCatching { JSONObject(text) }.getOrElse { JSONObject() }
                if (res.code == 401) {
                    // Session revoked or expired: drop it so the UI shows sign-in.
                    if (!path.startsWith("/api/web/auth/")) saveToken(null)
                }
                if (!res.isSuccessful) {
                    // Some auth replies (captcha, restore) carry useful JSON with a non-2xx code.
                    if (json.has("captchaRequired") || json.has("mfaRequired")) return@withContext json
                    throw ApiException(res.code, json.optString("error").ifEmpty { "Request failed (${res.code})" })
                }
                json
            }
        }

    // ---- Auth ---------------------------------------------------------------

    suspend fun signIn(username: String, password: String): SignInResult = try {
        val res = call("POST", "/api/web/auth/signin", JSONObject().put("username", username).put("password", password))
        when {
            res.optString("token").isNotEmpty() -> {
                saveToken(res.getString("token"))
                SignInResult.Success(res.optJSONObject("user")?.optString("username") ?: username)
            }
            res.optBoolean("mfaRequired") -> SignInResult.NeedsWeb("Two-factor authentication is required.")
            res.optBoolean("restoreRequired") -> SignInResult.NeedsWeb("This account needs to be restored.")
            res.optBoolean("captchaRequired") -> SignInResult.NeedsWeb("A security check is required.")
            else -> SignInResult.Error(res.optString("error").ifEmpty { "Sign-in failed" })
        }
    } catch (e: ApiException) {
        SignInResult.Error(e.message ?: "Sign-in failed")
    } catch (e: Exception) {
        SignInResult.Error("Couldn't reach Beatlab: ${e.message}")
    }

    suspend fun me(): String? =
        call("GET", "/api/web/me").optJSONObject("user")?.optString("username")

    suspend fun signOut() {
        runCatching { call("POST", "/api/web/auth/signout") }
        saveToken(null)
    }

    // ---- Browse -------------------------------------------------------------

    suspend fun home(): Home {
        val j = call("GET", "/api/web/home")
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
        val j = call("GET", "/api/web/library")
        return Library(
            playlists = playlists(j.optJSONArray("playlists")),
            liked = tracks(j.optJSONArray("likedTracks")),
            recent = tracks(j.optJSONArray("recentTracks")),
            albums = albums(j.optJSONArray("savedAlbums")),
            artists = artists(j.optJSONArray("followedArtists")),
        )
    }

    suspend fun search(q: String): SearchResults {
        val j = call("GET", "/api/web/search?q=${enc(q)}")
        return SearchResults(
            tracks = tracks(j.optJSONArray("tracks")),
            albums = albums(j.optJSONArray("albums")),
            artists = artists(j.optJSONArray("artists")),
        )
    }

    suspend fun collection(kind: CollectionKind, id: String): TrackList = when (kind) {
        CollectionKind.PLAYLIST -> {
            val j = call("GET", "/api/web/playlist/${enc(id)}")
            val p = j.optJSONObject("playlist") ?: JSONObject()
            TrackList(p.optString("name"), p.optString("ownerName"), absolute(p.optString("coverUrl")), tracks(j.optJSONArray("tracks")))
        }
        CollectionKind.ALBUM -> {
            val j = call("GET", "/api/web/album/${enc(id)}")
            val a = j.optJSONObject("album") ?: JSONObject()
            TrackList(a.optString("name"), a.optString("artist"), absolute(a.optString("coverUrl")), tracks(j.optJSONArray("tracks")))
        }
        CollectionKind.ARTIST -> {
            val j = call("GET", "/api/web/artist/${enc(id)}")
            val a = j.optJSONObject("artist") ?: JSONObject()
            TrackList(a.optString("name"), "Top songs", absolute(a.optString("coverUrl")), tracks(j.optJSONArray("topTracks")))
        }
    }

    /** Endless radio seeded from a track; used to keep music going after a queue ends. */
    suspend fun radio(seedTrackId: String, exclude: List<String>): List<Track> {
        val ex = exclude.takeLast(50).joinToString(",")
        return tracks(call("GET", "/api/web/radio?seed=${enc(seedTrackId)}&exclude=${enc(ex)}").optJSONArray("tracks"))
    }

    suspend fun setStarred(trackId: String, starred: Boolean) {
        call("POST", "/api/web/star", JSONObject().put("id", trackId).put("starred", starred).put("kind", "track"))
    }

    /** Feeds the server's taste engine (plays, skips, completions). */
    suspend fun event(trackId: String, kind: String, value: Double = 1.0) {
        runCatching {
            call("POST", "/api/web/event", JSONObject()
                .put("trackId", trackId).put("kind", kind).put("value", value).put("clientId", clientId))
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
        )
    }

    private fun playlists(a: JSONArray?) = a.mapObjects { o ->
        Collection(CollectionKind.PLAYLIST, o.optString("id"), o.optString("name"),
            o.optString("comment").ifEmpty { "${o.optInt("trackCount")} songs" }, absolute(o.optString("coverUrl")))
    }

    private fun mixes(a: JSONArray?) = a.mapObjects { o ->
        val covers = o.optJSONArray("covers")
        Collection(CollectionKind.PLAYLIST, o.optString("id"), o.optString("title"), o.optString("subtitle"),
            absolute(covers?.optString(0).orEmpty()))
    }

    private fun albums(a: JSONArray?) = a.mapObjects { o ->
        Collection(CollectionKind.ALBUM, o.optString("id"), o.optString("name"), o.optString("artist"), absolute(o.optString("coverUrl")))
    }

    private fun artists(a: JSONArray?) = a.mapObjects { o ->
        Collection(CollectionKind.ARTIST, o.optString("id"), o.optString("name"), "Artist", absolute(o.optString("coverUrl")))
    }
}
