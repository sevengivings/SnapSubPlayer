package com.snapsub.android.proxy

import com.snapsub.android.nas.NasClient
import com.snapsub.android.nas.guessMimeType
import java.io.BufferedOutputStream
import java.io.BufferedReader
import java.io.Closeable
import java.io.File
import java.io.InputStreamReader
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

class LocalRangeProxyServer(
    cacheRootDir: File,
    private val nasClient: NasClient,
    private val mediaPath: String,
    private val totalSizeBytes: Long,
) : Closeable {
    private val token = UUID.randomUUID().toString().replace("-", "")
    private val mimeType = guessMimeType(mediaPath)
    private val running = AtomicBoolean(true)
    private val serverSocket = ServerSocket(0, 16, InetAddress.getByName("127.0.0.1"))
    private val executor = Executors.newCachedThreadPool()
    private val nextReaderId = AtomicLong(1L)
    private val chunkCache = SharedMediaChunkCache(cacheRootDir, nasClient, mediaPath, totalSizeBytes)

    val url: String = "http://127.0.0.1:${serverSocket.localPort}/media/$token"
    val audioUrl: String = "$url?role=audio"

    fun streamCacheStats(): StreamCacheStats = chunkCache.snapshotStats()

    init {
        executor.submit { acceptLoop() }
    }

    private fun acceptLoop() {
        while (running.get()) {
            val socket = try {
                serverSocket.accept()
            } catch (_: Exception) {
                break
            }
            executor.submit { handleClient(socket) }
        }
    }

    private fun handleClient(socket: Socket) {
        socket.use { sock ->
            sock.soTimeout = 60_000
            val reader = BufferedReader(InputStreamReader(sock.getInputStream(), Charsets.ISO_8859_1))
            val requestLine = reader.readLine() ?: return
            val parts = requestLine.split(' ')
            if (parts.size < 2) return
            val method = parts[0].uppercase()
            val reqPath = parts[1].substringBefore('?')
            val reqQuery = parts[1].substringAfter('?', "")
            val isVideo = !reqQuery.contains("role=audio")

            var rangeHeader: String? = null
            while (true) {
                val line = reader.readLine() ?: break
                if (line.isEmpty()) break
                if (line.startsWith("Range:", ignoreCase = true)) {
                    rangeHeader = line.substringAfter(':').trim()
                }
            }

            val out = BufferedOutputStream(sock.getOutputStream(), 64 * 1024)
            if (reqPath != "/media/$token") {
                out.write("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray())
                out.flush()
                return
            }

            val (start, end, isPartial) = parseRange(rangeHeader, totalSizeBytes) ?: run {
                out.write(
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */$totalSizeBytes\r\nConnection: close\r\n\r\n"
                        .toByteArray()
                )
                out.flush()
                return
            }
            val contentLength = (end - start + 1).coerceAtLeast(0L)

            val headers = buildString {
                append(if (isPartial) "HTTP/1.1 206 Partial Content\r\n" else "HTTP/1.1 200 OK\r\n")
                append("Content-Type: $mimeType\r\n")
                append("Accept-Ranges: bytes\r\n")
                append("Content-Length: $contentLength\r\n")
                if (isPartial) {
                    append("Content-Range: bytes $start-$end/$totalSizeBytes\r\n")
                }
                append("Connection: close\r\n\r\n")
            }
            out.write(headers.toByteArray(Charsets.ISO_8859_1))
            out.flush()

            if (method == "HEAD" || contentLength == 0L) {
                return
            }

            val readerId = nextReaderId.getAndIncrement()
            chunkCache.registerReader(readerId, isVideo = isVideo)
            try {
                val buf = ByteArray(256 * 1024)
                var pos = start
                var remaining = contentLength
                while (running.get() && remaining > 0L) {
                    val toRead = minOf(buf.size.toLong(), remaining).toInt()
                    val n = chunkCache.readAt(pos, buf, 0, toRead, readerId, isVideo = isVideo)
                    if (n <= 0) break
                    try {
                        out.write(buf, 0, n)
                    } catch (_: Exception) {
                        break
                    }
                    pos += n
                    remaining -= n
                }
                runCatching { out.flush() }
            } finally {
                chunkCache.unregisterReader(readerId)
            }
        }
    }

    private fun parseRange(header: String?, total: Long): Triple<Long, Long, Boolean>? {
        if (total <= 0L) return Triple(0L, 0L, false)
        if (header.isNullOrBlank() || !header.startsWith("bytes=", ignoreCase = true)) {
            return Triple(0L, total - 1L, false)
        }
        val spec = header.substringAfter('=').substringBefore(',').trim()
        val dash = spec.indexOf('-')
        if (dash < 0) return null
        val startStr = spec.substring(0, dash).trim()
        val endStr = spec.substring(dash + 1).trim()
        val start: Long
        val end: Long
        if (startStr.isEmpty()) {
            val suffixLen = endStr.toLongOrNull() ?: return null
            if (suffixLen <= 0L) return null
            start = (total - suffixLen).coerceAtLeast(0L)
            end = total - 1L
        } else {
            start = startStr.toLongOrNull() ?: return null
            end = if (endStr.isEmpty()) total - 1L else (endStr.toLongOrNull() ?: return null)
        }
        if (start < 0L || start >= total || end < start) return null
        return Triple(start, end.coerceAtMost(total - 1L), true)
    }

    override fun close() {
        running.set(false)
        runCatching { serverSocket.close() }
        runCatching { chunkCache.close() }
        executor.shutdownNow()
    }
}
