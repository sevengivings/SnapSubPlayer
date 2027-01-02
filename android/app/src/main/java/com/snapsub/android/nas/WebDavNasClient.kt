package com.snapsub.android.nas

import android.util.Xml
import com.snapsub.android.data.NasServer
import com.snapsub.android.data.fileBaseNameWithoutExt
import com.snapsub.android.data.isVideoFileName
import okhttp3.ConnectionPool
import okhttp3.Credentials
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import org.xmlpull.v1.XmlPullParser
import java.io.InputStream
import java.io.StringReader
import java.net.URI
import java.net.URLDecoder
import java.net.URLEncoder
import java.util.concurrent.TimeUnit

class WebDavNasClient(private val server: NasServer) : NasClient {
    private val http = OkHttpClient.Builder()
        .connectionPool(ConnectionPool(6, 5, TimeUnit.MINUTES))
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .followRedirects(true)
        .build()

    private val authHeader: String? = if (server.username.isNotBlank()) {
        Credentials.basic(server.username.trim(), server.password)
    } else {
        null
    }

    private fun buildUrl(relPath: String, isCollection: Boolean = false): String {
        val scheme = if (server.useHttps) "https" else "http"
        val host = server.host.trim().trimEnd('/')
        val defaultPort = if (server.useHttps) 443 else 80
        val hostPart = if (server.port == defaultPort || server.port <= 0) host else "$host:${server.port}"
        val fullRel = joinNasPath(server.basePath, relPath)
        val encoded = fullRel.split('/')
            .filter { it.isNotEmpty() }
            .joinToString("/") { seg ->
                URLEncoder.encode(seg, Charsets.UTF_8.name()).replace("+", "%20")
            }
        val suffix = when {
            encoded.isEmpty() -> "/"
            isCollection -> "/$encoded/"
            else -> "/$encoded"
        }
        return "$scheme://$hostPart$suffix"
    }

    private fun Request.Builder.withAuth(): Request.Builder {
        if (authHeader != null) {
            header("Authorization", authHeader)
        }
        return this
    }

    override fun listDirectory(path: String): List<NasEntry> {
        val url = buildUrl(path, isCollection = true)
        val bodyXml = """
            <?xml version="1.0" encoding="utf-8" ?>
            <d:propfind xmlns:d="DAV:">
              <d:prop>
                <d:displayname/>
                <d:getcontentlength/>
                <d:resourcetype/>
              </d:prop>
            </d:propfind>
        """.trimIndent()
        val req = Request.Builder()
            .url(url)
            .withAuth()
            .header("Depth", "1")
            .method("PROPFIND", bodyXml.toRequestBody("application/xml; charset=utf-8".toMediaType()))
            .build()

        val xmlText = http.newCall(req).execute().use { resp ->
            if (!resp.isSuccessful && resp.code != 207) {
                throw IllegalStateException("WebDAV PROPFIND 실패 (HTTP ${resp.code}): $url")
            }
            resp.body?.string().orEmpty()
        }

        val requestPathNorm = decodeUriPath(url).trimEnd('/')
        val parsedItems = parseMultiStatus(xmlText)
        val rawFiles = parsedItems.filter { item ->
            val decoded = decodeUriPath(item.href).trimEnd('/')
            decoded.isNotEmpty() && decoded != requestPathNorm
        }

        val srtNames = rawFiles
            .asSequence()
            .filter { !it.isDirectory }
            .map { it.name.lowercase() }
            .filter { it.endsWith(".srt") }
            .toSet()

        val entries = mutableListOf<NasEntry>()
        for (item in rawFiles) {
            if (!item.isDirectory && !isVideoFileName(item.name)) continue
            val relPath = joinNasPath(path, item.name)
            var hasTr = false
            var hasOrig = false
            if (!item.isDirectory) {
                val stem = fileBaseNameWithoutExt(item.name).lowercase()
                hasTr = "$stem.srt" in srtNames
                val prefix = "$stem."
                hasOrig = srtNames.any { it.startsWith(prefix) && it.endsWith(".srt") && it != "$stem.srt" }
            }
            entries.add(
                NasEntry(
                    name = item.name,
                    path = relPath,
                    isDirectory = item.isDirectory,
                    sizeBytes = item.sizeBytes,
                    hasTranslatedSrt = hasTr,
                    hasOriginalSrt = hasOrig,
                )
            )
        }

        return entries.sortedWith(compareByDescending<NasEntry> { it.isDirectory }.thenBy { it.name.lowercase() })
    }

    override fun openRandomAccess(path: String, knownSizeBytes: Long?): RandomAccessMedia {
        val url = buildUrl(path, isCollection = false)
        val size = knownSizeBytes?.takeIf { it > 0L } ?: queryContentLength(url)
        return WebDavRandomAccessMedia(http, url, authHeader, size)
    }

    override fun readSmallTextFile(path: String, maxBytes: Int): String? {
        return runCatching {
            val url = buildUrl(path, isCollection = false)
            val req = Request.Builder().url(url).withAuth().get().build()
            http.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) return null
                val cl = resp.header("Content-Length")?.toLongOrNull()
                if (cl != null && cl > maxBytes) return null
                val bytes = resp.body?.bytes() ?: return null
                if (bytes.size > maxBytes) return null
                String(bytes, Charsets.UTF_8)
            }
        }.getOrNull()
    }

    private fun queryContentLength(url: String): Long {
        val headReq = Request.Builder().url(url).withAuth().head().build()
        http.newCall(headReq).execute().use { resp ->
            if (resp.isSuccessful) {
                val cl = resp.header("Content-Length")?.toLongOrNull()
                if (cl != null && cl > 0L) return cl
            }
        }
        val rangeReq = Request.Builder().url(url).withAuth().header("Range", "bytes=0-0").get().build()
        http.newCall(rangeReq).execute().use { resp ->
            val cr = resp.header("Content-Range")
            val total = cr?.substringAfterLast('/')?.trim()?.toLongOrNull()
            if (total != null && total > 0L) return total
            val cl = resp.header("Content-Length")?.toLongOrNull()
            if (cl != null && cl > 0L) return cl
        }
        throw IllegalStateException("WebDAV 파일 크기를 확인할 수 없습니다: $url")
    }

    override fun close() {
        runCatching { http.connectionPool.evictAll() }
    }

    private data class DavItem(
        val href: String,
        val name: String,
        val isDirectory: Boolean,
        val sizeBytes: Long,
    )

    private fun parseMultiStatus(xml: String): List<DavItem> {
        val parser = Xml.newPullParser()
        parser.setFeature(XmlPullParser.FEATURE_PROCESS_NAMESPACES, false)
        parser.setInput(StringReader(xml))

        val out = mutableListOf<DavItem>()
        var inResponse = false
        var currentTag = ""
        var href = ""
        var displayName = ""
        var contentLength = 0L
        var isCollection = false

        var event = parser.eventType
        while (event != XmlPullParser.END_DOCUMENT) {
            when (event) {
                XmlPullParser.START_TAG -> {
                    val tag = localTagName(parser.name)
                    currentTag = tag
                    when (tag) {
                        "response" -> {
                            inResponse = true
                            href = ""
                            displayName = ""
                            contentLength = 0L
                            isCollection = false
                        }
                        "collection" -> if (inResponse) isCollection = true
                    }
                }
                XmlPullParser.TEXT -> {
                    if (inResponse) {
                        val txt = parser.text?.trim().orEmpty()
                        if (txt.isNotEmpty()) {
                            when (currentTag) {
                                "href" -> href = txt
                                "displayname" -> displayName = txt
                                "getcontentlength" -> contentLength = txt.toLongOrNull() ?: 0L
                            }
                        }
                    }
                }
                XmlPullParser.END_TAG -> {
                    val tag = localTagName(parser.name)
                    if (tag == "response" && inResponse) {
                        inResponse = false
                        val decodedPath = decodeUriPath(href).trimEnd('/')
                        val fallbackName = decodedPath.substringAfterLast('/', "")
                        val name = if (displayName.isNotBlank()) displayName else fallbackName
                        if (href.isNotBlank() && name.isNotBlank()) {
                            out.add(DavItem(href, name, isCollection, contentLength))
                        }
                    }
                    currentTag = ""
                }
            }
            event = parser.next()
        }
        return out
    }

    private fun localTagName(raw: String): String =
        raw.substringAfter(':').lowercase()

    private fun decodeUriPath(raw: String): String {
        val pathOnly = runCatching { URI(raw).rawPath ?: raw }.getOrDefault(raw)
        return runCatching { URLDecoder.decode(pathOnly, Charsets.UTF_8.name()) }.getOrDefault(pathOnly)
    }
}

private class WebDavRandomAccessMedia(
    private val http: OkHttpClient,
    private val url: String,
    private val authHeader: String?,
    override val sizeBytes: Long,
) : RandomAccessMedia {
    private var activeResp: Response? = null
    private var activeStream: InputStream? = null
    private var cursorPos: Long = -1L

    private fun closeStream() {
        runCatching { activeStream?.close() }
        runCatching { activeResp?.close() }
        activeStream = null
        activeResp = null
        cursorPos = -1L
    }

    private fun ensureStreamAt(offset: Long): InputStream {
        val existing = activeStream
        if (existing != null && cursorPos == offset) {
            return existing
        }
        closeStream()
        val reqBuilder = Request.Builder()
            .url(url)
            .header("Range", "bytes=$offset-")
            .get()
        if (authHeader != null) {
            reqBuilder.header("Authorization", authHeader)
        }
        val resp = http.newCall(reqBuilder.build()).execute()
        if (!resp.isSuccessful && resp.code != 206) {
            resp.close()
            throw IllegalStateException("WebDAV Range 읽기 실패 (HTTP ${resp.code})")
        }
        val stream = resp.body?.byteStream() ?: run {
            resp.close()
            throw IllegalStateException("WebDAV 응답 본문이 비어 있습니다.")
        }
        activeResp = resp
        activeStream = stream
        cursorPos = offset
        return stream
    }

    override fun readRangeExact(
        offset: Long,
        dest: ByteArray,
        destOffset: Int,
        length: Int,
    ): Int {
        if (offset < 0L || offset >= sizeBytes || length <= 0) return -1
        val clamped = minOf(length.toLong(), sizeBytes - offset).toInt()
        if (clamped <= 0) return 0
        val endOffset = offset + clamped - 1L
        val reqBuilder = Request.Builder()
            .url(url)
            .header("Range", "bytes=$offset-$endOffset")
            .get()
        if (authHeader != null) {
            reqBuilder.header("Authorization", authHeader)
        }
        http.newCall(reqBuilder.build()).execute().use { resp ->
            if (resp.code == 200 && offset > 0L) {
                throw IllegalStateException("WebDAV 서버가 Range 요청을 무시했습니다 (HTTP 200)")
            }
            if (!resp.isSuccessful && resp.code != 206) {
                throw IllegalStateException("WebDAV Range 읽기 실패 (HTTP ${resp.code})")
            }
            val stream = resp.body?.byteStream()
                ?: throw IllegalStateException("WebDAV 응답 본문이 비어 있습니다.")
            var filled = 0
            while (filled < clamped) {
                val n = stream.read(dest, destOffset + filled, clamped - filled)
                if (n <= 0) break
                filled += n
            }
            return if (filled <= 0) -1 else filled
        }
    }

    @Synchronized
    override fun readAt(offset: Long, buffer: ByteArray, bufferOffset: Int, length: Int): Int {
        if (offset >= sizeBytes) return -1
        val stream = ensureStreamAt(offset)
        val n = stream.read(buffer, bufferOffset, length)
        if (n > 0) {
            cursorPos += n
        } else if (n == -1) {
            closeStream()
        }
        return n
    }

    @Synchronized
    override fun close() {
        closeStream()
    }
}
