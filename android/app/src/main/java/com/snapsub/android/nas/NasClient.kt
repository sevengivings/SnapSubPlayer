package com.snapsub.android.nas

import com.snapsub.android.data.NasProtocol
import com.snapsub.android.data.NasServer
import java.io.Closeable

data class NasEntry(
    val name: String,
    val path: String,
    val isDirectory: Boolean,
    val sizeBytes: Long,
    val hasTranslatedSrt: Boolean = false,
    val hasOriginalSrt: Boolean = false,
)

interface RandomAccessMedia : Closeable {
    val sizeBytes: Long
    fun readAt(offset: Long, buffer: ByteArray, bufferOffset: Int = 0, length: Int = buffer.size - bufferOffset): Int

    fun readRangeExact(
        offset: Long,
        dest: ByteArray,
        destOffset: Int = 0,
        length: Int = dest.size - destOffset,
    ): Int {
        if (offset < 0L || offset >= sizeBytes || length <= 0) return -1
        val expected = minOf(length.toLong(), sizeBytes - offset).toInt()
        var filled = 0
        while (filled < expected) {
            val n = readAt(offset + filled, dest, destOffset + filled, expected - filled)
            if (n <= 0) break
            filled += n
        }
        return if (filled <= 0) -1 else filled
    }
}

interface NasClient : Closeable {
    fun listDirectory(path: String): List<NasEntry>
    fun openRandomAccess(path: String, knownSizeBytes: Long? = null): RandomAccessMedia
    fun readSmallTextFile(path: String, maxBytes: Int = 2 * 1024 * 1024): String?
}

fun createNasClient(server: NasServer): NasClient = when (server.protocol) {
    NasProtocol.SMB -> SmbNasClient(server)
    NasProtocol.WEBDAV -> WebDavNasClient(server)
}

fun guessMimeType(path: String): String {
    val ext = path.substringAfterLast('.', "").lowercase()
    return when (ext) {
        "mp4", "m4v" -> "video/mp4"
        "mkv" -> "video/x-matroska"
        "webm" -> "video/webm"
        "mov" -> "video/quicktime"
        "avi" -> "video/x-msvideo"
        "ts", "m2ts" -> "video/mp2t"
        "wmv" -> "video/x-ms-wmv"
        "flv" -> "video/x-flv"
        "3gp" -> "video/3gpp"
        else -> "application/octet-stream"
    }
}

fun joinNasPath(parent: String, child: String): String {
    val p = parent.trim().trim('/')
    val c = child.trim().trim('/')
    return when {
        p.isEmpty() -> c
        c.isEmpty() -> p
        else -> "$p/$c"
    }
}

fun parentNasPath(path: String): String? {
    val clean = path.trim().trim('/')
    if (clean.isEmpty()) return null
    val idx = clean.lastIndexOf('/')
    return if (idx < 0) "" else clean.substring(0, idx)
}
