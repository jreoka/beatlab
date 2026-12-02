package com.beatlab.app.playback

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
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
 *
 * Auto decodes artwork as a bitmap, so the server's generated SVG
 * placeholders (a gradient with an initial letter, served when a track has
 * no real art) come out blank there even though the web player shows them
 * fine. Callers may therefore hand over several candidate URLs (a mix
 * carries up to four covers): the first candidate that turns out to be a
 * real raster image wins, and if none does, a PNG placeholder drawn on
 * device is served instead of the undecodable SVG.
 */
class ArtworkProvider : ContentProvider() {

    companion object {
        private const val AUTHORITY = "com.beatlab.app.artwork"
        private const val MAX_CACHE_FILES = 400
        private const val PLACEHOLDER_NAME = "placeholder.png"

        private fun encode(url: String) =
            Base64.encodeToString(url.toByteArray(), Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)

        fun uriFor(httpUrl: String): Uri? {
            if (httpUrl.isEmpty()) return null
            return Uri.Builder().scheme("content").authority(AUTHORITY).appendPath(encode(httpUrl)).build()
        }

        /** One URI carrying every candidate; [openFile] tries them in order. */
        fun uriFor(urls: List<String>): Uri? {
            // Base64's URL-safe alphabet has no '.', so it separates segments.
            val encoded = urls.filter { it.isNotEmpty() }.distinct().map(::encode)
            if (encoded.isEmpty()) return null
            return Uri.Builder().scheme("content").authority(AUTHORITY)
                .appendPath(encoded.joinToString(".")).build()
        }
    }

    override fun onCreate() = true

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        val ctx = context ?: throw FileNotFoundException()
        val segment = uri.lastPathSegment ?: throw FileNotFoundException()
        val urls = segment.split('.').map { part ->
            try {
                String(Base64.decode(part, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING))
            } catch (e: IllegalArgumentException) {
                throw FileNotFoundException("Bad artwork URI")
            }
        }
        // The provider is exported, so only ever fetch from the Beatlab server
        // (the trailing slash stops "https://server.evil.example" matching).
        val candidates = urls.filter { it.startsWith(Api.SERVER + "/") }
        if (candidates.isEmpty()) throw FileNotFoundException("Unexpected artwork host")

        val dir = File(ctx.cacheDir, "artwork").apply { mkdirs() }
        for (url in candidates) {
            fetchRaster(dir, url)?.let { file ->
                return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
            }
        }
        // Every candidate was the server's SVG placeholder (or failed):
        // serve a raster placeholder rather than an image Auto cannot decode.
        return ParcelFileDescriptor.open(placeholderFile(dir), ParcelFileDescriptor.MODE_READ_ONLY)
    }

    /** The cached or freshly downloaded file for [url], or null if it is not a raster image. */
    private fun fetchRaster(dir: File, url: String): File? {
        val file = File(dir, sha1(url))
        if (file.exists() && file.length() > 0L) {
            // Entries cached by older versions may be SVG; skip those without
            // re-downloading the same placeholder.
            return if (isSvg(file)) null else file
        }
        val tmp = File(dir, file.name + ".part")
        return try {
            Api.http.newCall(Request.Builder().url(url).build()).execute().use { res ->
                if (!res.isSuccessful) return null
                tmp.outputStream().use { out -> res.body!!.byteStream().copyTo(out) }
            }
            if (isSvg(tmp)) {
                tmp.delete()
                null
            } else {
                tmp.renameTo(file)
                trim(dir)
                file
            }
        } catch (e: Exception) {
            tmp.delete()
            null
        }
    }

    /** The server's placeholders are SVG text; raster formats start with binary magic. */
    private fun isSvg(file: File): Boolean {
        val head = try {
            val buf = ByteArray(512)
            val n = file.inputStream().use { it.read(buf) }
            if (n > 0) buf.copyOf(n) else ByteArray(0)
        } catch (e: Exception) {
            return false
        }
        var i = 0
        // Skip a UTF-8 BOM and any leading whitespace.
        if (head.size >= 3 && head[0] == 0xEF.toByte() && head[1] == 0xBB.toByte() && head[2] == 0xBF.toByte()) i = 3
        while (i < head.size && head[i].toInt().toChar().isWhitespace()) i++
        if (i >= head.size || head[i] != '<'.code.toByte()) return false
        return String(head, Charsets.UTF_8).contains("<svg", ignoreCase = true)
    }

    /** The app icon's mark on Night Garden, drawn once and reused. */
    private fun placeholderFile(dir: File): File {
        val file = File(dir, PLACEHOLDER_NAME)
        if (file.exists() && file.length() > 0L) return file
        val size = 600
        val bmp = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bmp)
        canvas.drawColor(Color.rgb(28, 31, 25))
        val disc = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.rgb(211, 95, 58) }
        canvas.drawCircle(size / 2f, size / 2f, 218f, disc)
        val stem = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.rgb(251, 244, 232) }
        fun stemAt(cx: Float, halfHeight: Float) {
            val r = 26f
            canvas.drawRoundRect(
                RectF(cx - r, size / 2f - halfHeight, cx + r, size / 2f + halfHeight),
                r, r, stem,
            )
        }
        stemAt(205f, 62f)
        stemAt(300f, 128f)
        stemAt(395f, 92f)
        val tmp = File(dir, PLACEHOLDER_NAME + ".part")
        tmp.outputStream().use { bmp.compress(Bitmap.CompressFormat.PNG, 100, it) }
        bmp.recycle()
        tmp.renameTo(file)
        return file
    }

    private fun trim(dir: File) {
        val files = dir.listFiles()?.filter { !it.name.endsWith(".part") && it.name != PLACEHOLDER_NAME } ?: return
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
