package com.beatlab.app.playback

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.util.Base64
import com.beatlab.app.api.Api
import okhttp3.Request
import java.io.File
import java.io.FileNotFoundException
import java.security.MessageDigest

/**
 * Android Auto (and some notification surfaces) only load artwork from
 * content:// URIs. This provider downloads the server's cover art on demand
 * and serves it from a small on-disk cache.
 */
class ArtworkProvider : ContentProvider() {

    companion object {
        private const val AUTHORITY = "com.beatlab.app.artwork"
        private const val MAX_CACHE_FILES = 400

        fun uriFor(httpUrl: String): Uri? {
            if (httpUrl.isEmpty()) return null
            val encoded = Base64.encodeToString(httpUrl.toByteArray(), Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)
            return Uri.Builder().scheme("content").authority(AUTHORITY).appendPath(encoded).build()
        }
    }

    override fun onCreate() = true

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        val ctx = context ?: throw FileNotFoundException()
        val encoded = uri.lastPathSegment ?: throw FileNotFoundException()
        val url = String(Base64.decode(encoded, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING))
        // The provider is exported, so only ever fetch from the Beatlab server
        // (the trailing slash stops "https://server.evil.example" matching).
        if (!url.startsWith(Api.SERVER + "/")) throw FileNotFoundException("Unexpected artwork host")

        val dir = File(ctx.cacheDir, "artwork").apply { mkdirs() }
        val file = File(dir, sha1(url))
        if (!file.exists() || file.length() == 0L) {
            val tmp = File(dir, file.name + ".part")
            try {
                Api.http.newCall(Request.Builder().url(url).build()).execute().use { res ->
                    if (!res.isSuccessful) throw FileNotFoundException("HTTP ${res.code}")
                    tmp.outputStream().use { out -> res.body!!.byteStream().copyTo(out) }
                }
                tmp.renameTo(file)
            } catch (e: Exception) {
                tmp.delete()
                throw FileNotFoundException(e.message)
            }
            trim(dir)
        }
        return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
    }

    private fun trim(dir: File) {
        val files = dir.listFiles()?.filter { !it.name.endsWith(".part") } ?: return
        if (files.size <= MAX_CACHE_FILES) return
        files.sortedBy { it.lastModified() }.take(files.size - MAX_CACHE_FILES).forEach { it.delete() }
    }

    private fun sha1(s: String) = MessageDigest.getInstance("SHA-1").digest(s.toByteArray())
        .joinToString("") { "%02x".format(it) }

    override fun getType(uri: Uri) = "image/*"
    override fun query(uri: Uri, p: Array<out String>?, s: String?, a: Array<out String>?, o: String?): Cursor? = null
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, s: String?, a: Array<out String>?) = 0
    override fun update(uri: Uri, v: ContentValues?, s: String?, a: Array<out String>?) = 0
}
