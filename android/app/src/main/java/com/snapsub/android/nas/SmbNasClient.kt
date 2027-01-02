package com.snapsub.android.nas

import com.hierynomus.msdtyp.AccessMask
import com.hierynomus.msfscc.FileAttributes
import com.hierynomus.mssmb2.SMB2CreateDisposition
import com.hierynomus.mssmb2.SMB2ShareAccess
import com.hierynomus.smbj.SMBClient
import com.hierynomus.smbj.SmbConfig
import com.hierynomus.smbj.auth.AuthenticationContext
import com.hierynomus.smbj.connection.Connection
import com.hierynomus.smbj.session.Session
import com.hierynomus.smbj.share.DiskShare
import com.hierynomus.smbj.share.File
import com.snapsub.android.data.NasServer
import com.snapsub.android.data.fileBaseNameWithoutExt
import com.snapsub.android.data.isVideoFileName
import java.io.ByteArrayOutputStream
import java.util.concurrent.TimeUnit

class SmbNasClient(private val server: NasServer) : NasClient {
    private val config = SmbConfig.builder()
        .withTimeout(30, TimeUnit.SECONDS)
        .withSoTimeout(60, TimeUnit.SECONDS)
        .withMultiProtocolNegotiate(true)
        .withReadBufferSize(1024 * 1024)
        .withBufferSize(1024 * 1024)
        .build()

    private val client = SMBClient(config)
    private var connection: Connection? = null
    private var session: Session? = null
    private var share: DiskShare? = null
    private val lock = Any()

    private fun ensureShare(): DiskShare = synchronized(lock) {
        val existingConn = connection
        val existing = share
        if (existingConn != null && existingConn.isConnected && existing != null && existing.isConnected) {
            return existing
        }
        resetConnectionLocked()
        val shareName = server.share.trim().trim('/', '\\')
        require(shareName.isNotEmpty()) { "SMB 공유 이름(Share)이 비어 있습니다." }
        val conn = client.connect(server.host.trim(), server.port)
        val auth = if (server.username.isBlank()) {
            AuthenticationContext.anonymous()
        } else {
            AuthenticationContext(
                server.username.trim(),
                server.password.toCharArray(),
                server.domain.trim()
            )
        }
        val sess = conn.authenticate(auth)
        val connectedShare = sess.connectShare(shareName) as? DiskShare
            ?: throw IllegalStateException("'$shareName'은(는) 파일 공유(DiskShare)가 아닙니다.")
        connection = conn
        session = sess
        share = connectedShare
        connectedShare
    }

    private fun resetConnectionLocked() {
        runCatching { share?.close() }
        runCatching { session?.close() }
        runCatching { connection?.close() }
        share = null
        session = null
        connection = null
    }

    private fun toSmbPath(path: String): String {
        val combined = joinNasPath(server.basePath, path)
        return combined.replace('/', '\\')
    }

    override fun listDirectory(path: String): List<NasEntry> {
        val disk = ensureShare()
        val smbDir = toSmbPath(path)
        val rawItems = disk.list(smbDir)

        val srtNames = rawItems
            .asSequence()
            .filter { (it.fileAttributes and FileAttributes.FILE_ATTRIBUTE_DIRECTORY.value) == 0L }
            .map { it.fileName }
            .filter { it.lowercase().endsWith(".srt") }
            .map { it.lowercase() }
            .toSet()

        val entries = mutableListOf<NasEntry>()
        for (item in rawItems) {
            val name = item.fileName
            if (name == "." || name == "..") continue
            val isDir = (item.fileAttributes and FileAttributes.FILE_ATTRIBUTE_DIRECTORY.value) != 0L
            if (!isDir && !isVideoFileName(name)) continue

            val relPath = joinNasPath(path, name)
            var hasTr = false
            var hasOrig = false
            if (!isDir) {
                val stem = fileBaseNameWithoutExt(name).lowercase()
                hasTr = "$stem.srt" in srtNames
                val prefix = "$stem."
                hasOrig = srtNames.any { it.startsWith(prefix) && it.endsWith(".srt") && it != "$stem.srt" }
            }

            entries.add(
                NasEntry(
                    name = name,
                    path = relPath,
                    isDirectory = isDir,
                    sizeBytes = item.endOfFile,
                    hasTranslatedSrt = hasTr,
                    hasOriginalSrt = hasOrig,
                )
            )
        }

        return entries.sortedWith(compareByDescending<NasEntry> { it.isDirectory }.thenBy { it.name.lowercase() })
    }

    override fun openRandomAccess(path: String, knownSizeBytes: Long?): RandomAccessMedia {
        val smbPath = toSmbPath(path)
        var lastError: Throwable? = null
        for (attempt in 0..1) {
            try {
                val disk = ensureShare()
                val file = disk.openFile(
                    smbPath,
                    setOf(AccessMask.GENERIC_READ),
                    null,
                    SMB2ShareAccess.ALL,
                    SMB2CreateDisposition.FILE_OPEN,
                    null
                )
                val size = knownSizeBytes?.takeIf { it > 0L }
                    ?: file.fileInformation.standardInformation.endOfFile
                return SmbRandomAccessMedia(file, size)
            } catch (t: Throwable) {
                lastError = t
                if (attempt == 0) {
                    synchronized(lock) { resetConnectionLocked() }
                }
            }
        }
        throw lastError ?: IllegalStateException("SMB 파일을 열 수 없습니다: $smbPath")
    }

    override fun readSmallTextFile(path: String, maxBytes: Int): String? {
        return runCatching {
            val disk = ensureShare()
            val smbPath = toSmbPath(path)
            if (!disk.fileExists(smbPath)) return null
            disk.openFile(
                smbPath,
                setOf(AccessMask.GENERIC_READ),
                null,
                SMB2ShareAccess.ALL,
                SMB2CreateDisposition.FILE_OPEN,
                null
            ).use { file ->
                val total = file.fileInformation.standardInformation.endOfFile
                if (total <= 0L || total > maxBytes) return null
                val out = ByteArrayOutputStream(total.toInt())
                val buf = ByteArray(16 * 1024)
                var offset = 0L
                while (offset < total) {
                    val toRead = minOf(buf.size.toLong(), total - offset).toInt()
                    val n = file.read(buf, offset, 0, toRead)
                    if (n <= 0) break
                    out.write(buf, 0, n)
                    offset += n
                }
                out.toString(Charsets.UTF_8.name())
            }
        }.getOrNull()
    }

    override fun close() = synchronized(lock) {
        runCatching { share?.close() }
        runCatching { session?.close() }
        runCatching { connection?.close() }
        runCatching { client.close() }
        share = null
        session = null
        connection = null
    }
}

private class SmbRandomAccessMedia(
    private val file: File,
    override val sizeBytes: Long,
) : RandomAccessMedia {
    override fun readAt(offset: Long, buffer: ByteArray, bufferOffset: Int, length: Int): Int {
        if (offset >= sizeBytes) return -1
        val toRead = minOf(length.toLong(), sizeBytes - offset).toInt()
        if (toRead <= 0) return 0
        val n = file.read(buffer, offset, bufferOffset, toRead)
        return if (n == 0) -1 else n
    }

    override fun close() {
        runCatching { file.close() }
    }
}
