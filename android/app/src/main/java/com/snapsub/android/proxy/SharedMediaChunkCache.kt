package com.snapsub.android.proxy

import android.os.SystemClock
import android.util.Log
import com.snapsub.android.nas.NasClient
import com.snapsub.android.nas.RandomAccessMedia
import java.io.Closeable
import java.io.File
import java.io.RandomAccessFile
import java.util.ArrayDeque
import java.util.TreeSet
import java.util.UUID
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong

data class StreamCacheStats(
    val downloadBytesPerSec: Long = 0L,
    val cachedAheadBytes: Long = 0L,
    val cachedTotalBytes: Long = 0L,
    val prefetchTargetBytes: Long = 0L,
)

/**
 * Shared 1 MiB chunked RAM + disk cache with a unified 3-worker priority scheduler,
 * singleflight deduplication, video-over-audio prioritization, and live throughput telemetry.
 */
class SharedMediaChunkCache(
    private val cacheRootDir: File,
    private val nasClient: NasClient,
    private val mediaPath: String,
    private val totalSizeBytes: Long,
) : Closeable {
    companion object {
        private const val TAG = "SnapSubCache"
        const val CHUNK_SIZE = 1024 * 1024 // 1 MiB
        private const val WORKER_COUNT = 3
        private const val MAX_DISK_BYTES = 512L * 1024 * 1024 // 512 MiB ceiling
        private const val MIN_DISK_BYTES = 64L * 1024 * 1024 // 64 MiB floor
        private const val RAM_CACHE_CHUNKS = 8 // 8 MiB hot LRU
        private const val IMMEDIATE_LOOKAHEAD_CHUNKS = 4 // Keep next 4 MiB ahead of video urgent
        private const val PROTECTED_AHEAD_CHUNKS = 16
        private const val SPEED_WINDOW_MS = 6_000L
        private const val LOG_INTERVAL_MS = 5_000L
        private val activeInstances = AtomicInteger(0)
    }

    private val running = AtomicBoolean(true)
    private val totalChunks: Long = if (totalSizeBytes <= 0L) 0L else {
        (totalSizeBytes + CHUNK_SIZE - 1L) / CHUNK_SIZE
    }

    private val sessionDir: File
    private val maxDiskChunks: Int
    private val prefetchAheadChunks: Int

    private val cacheLock = Any()
    private val ramCache = object : LinkedHashMap<Long, ByteArray>(16, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<Long, ByteArray>?): Boolean =
            size > RAM_CACHE_CHUNKS
    }
    private val diskChunks = LinkedHashMap<Long, File>(64, 0.75f, true)
    private val inFlight = ConcurrentHashMap<Long, CompletableFuture<ByteArray?>>()

    private val exoReaders = ConcurrentHashMap<Long, Long>() // readerId -> non-trailer chunk
    private val audioReaders = ConcurrentHashMap<Long, Long>() // readerId -> non-trailer chunk
    @Volatile
    private var lastVideoAnchorChunk: Long = 0L

    private val workLock = Object()
    private val exoDemandQueue = TreeSet<Long>()
    private val audioDemandQueue = TreeSet<Long>()
    private val activeFetchChunks = HashSet<Long>()

    private val workerMedias = arrayOfNulls<RandomAccessMedia>(WORKER_COUNT)
    private val workers: List<Thread>

    // Telemetry
    private val statsLock = Any()
    private val recentSamples = ArrayDeque<Pair<Long, Long>>() // (elapsedRealtimeMs, bytes)
    private val cacheHits = AtomicLong(0L)
    private val cacheMisses = AtomicLong(0L)
    @Volatile
    private var lastLogAtMs: Long = 0L

    private data class PickedJob(
        val chunkIndex: Long,
        val future: CompletableFuture<ByteArray?>,
        val priorityLabel: String,
    )

    init {
        cacheRootDir.mkdirs()
        if (activeInstances.getAndIncrement() == 0) {
            cacheRootDir.listFiles()?.forEach { child ->
                if (child.isDirectory && child.name.startsWith("s_")) {
                    runCatching { child.deleteRecursively() }
                }
            }
        }
        sessionDir = File(cacheRootDir, "s_${UUID.randomUUID().toString().replace("-", "")}").apply {
            mkdirs()
        }

        val usable = runCatching { cacheRootDir.usableSpace }.getOrDefault(MAX_DISK_BYTES * 4)
        val budgetBytes = (usable / 4L).coerceIn(MIN_DISK_BYTES, MAX_DISK_BYTES)
        maxDiskChunks = (budgetBytes / CHUNK_SIZE).toInt().coerceAtLeast(24)
        prefetchAheadChunks = minOf(256, maxDiskChunks - 16).coerceAtLeast(8)

        Log.i(
            TAG,
            "Initialized chunk cache: size=${totalSizeBytes / (1024 * 1024)}MiB " +
                "budget=${maxDiskChunks}MiB prefetchAhead=${prefetchAheadChunks}MiB workers=$WORKER_COUNT"
        )

        workers = (0 until WORKER_COUNT).map { workerIdx ->
            Thread({ workerLoop(workerIdx) }, "SnapSubFetch-$workerIdx").apply {
                isDaemon = true
                start()
            }
        }
    }

    fun registerReader(readerId: Long, isVideo: Boolean = true) {
        if (!running.get()) return
        if (isVideo) {
            exoReaders[readerId] = lastVideoAnchorChunk
        } else {
            audioReaders[readerId] = lastVideoAnchorChunk
        }
    }

    fun unregisterReader(readerId: Long) {
        exoReaders.remove(readerId)
        audioReaders.remove(readerId)
    }

    private fun isTrailerChunk(chunkIndex: Long): Boolean =
        totalChunks > 16L && chunkIndex >= totalChunks - 4L

    private fun updateAnchor(readerId: Long, chunkIndex: Long, isVideo: Boolean) {
        if (isTrailerChunk(chunkIndex)) return
        if (isVideo) {
            val prev = exoReaders.put(readerId, chunkIndex)
            lastVideoAnchorChunk = chunkIndex
            if (prev == null || chunkIndex != prev) {
                synchronized(workLock) {
                    workLock.notifyAll()
                }
            }
        } else {
            audioReaders[readerId] = chunkIndex
        }
    }

    private fun currentVideoAnchorChunk(): Long {
        var minChunk = Long.MAX_VALUE
        for (v in exoReaders.values) {
            if (v < minChunk) minChunk = v
        }
        val anchor = if (minChunk != Long.MAX_VALUE) minChunk else lastVideoAnchorChunk
        return anchor.coerceIn(0L, (totalChunks - 1L).coerceAtLeast(0L))
    }

    fun readAt(
        offset: Long,
        dest: ByteArray,
        destOffset: Int,
        length: Int,
        readerId: Long,
        isVideo: Boolean = true,
    ): Int {
        if (!running.get() || offset < 0L || offset >= totalSizeBytes || length <= 0) return -1
        val chunkIndex = offset / CHUNK_SIZE
        val inChunkOffset = (offset % CHUNK_SIZE).toInt()
        val expectedChunkLen = expectedLengthForChunk(chunkIndex)
        if (inChunkOffset >= expectedChunkLen) return -1
        val toCopy = minOf(length, expectedChunkLen - inChunkOffset)

        updateAnchor(readerId, chunkIndex, isVideo)

        // Fast path 1: hot RAM cache
        synchronized(cacheLock) {
            val ram = ramCache[chunkIndex]
            if (ram != null && inChunkOffset < ram.size) {
                val n = minOf(toCopy, ram.size - inChunkOffset)
                System.arraycopy(ram, inChunkOffset, dest, destOffset, n)
                cacheHits.incrementAndGet()
                return n
            }
            // Fast path 2: disk cache slice
            val diskFile = diskChunks[chunkIndex]
            if (diskFile != null && diskFile.isFile) {
                val readFromDisk = runCatching {
                    RandomAccessFile(diskFile, "r").use { raf ->
                        raf.seek(inChunkOffset.toLong())
                        raf.read(dest, destOffset, toCopy)
                    }
                }.getOrDefault(-1)
                if (readFromDisk > 0) {
                    cacheHits.incrementAndGet()
                    return readFromDisk
                }
                diskChunks.remove(chunkIndex)
            }
        }

        // Miss: enqueue with role priority and await singleflight future
        cacheMisses.incrementAndGet()
        val chunkData = awaitChunk(chunkIndex, isVideo) ?: return -1
        if (inChunkOffset >= chunkData.size) return -1
        val n = minOf(toCopy, chunkData.size - inChunkOffset)
        System.arraycopy(chunkData, inChunkOffset, dest, destOffset, n)
        return n
    }

    private fun awaitChunk(chunkIndex: Long, isVideo: Boolean): ByteArray? {
        if (!running.get()) return null
        val created = CompletableFuture<ByteArray?>()
        val existing = inFlight.putIfAbsent(chunkIndex, created)
        val targetFuture = if (existing != null) {
            if (isVideo) {
                synchronized(workLock) {
                    if (audioDemandQueue.remove(chunkIndex)) {
                        exoDemandQueue.add(chunkIndex)
                        workLock.notifyAll()
                    }
                }
            }
            existing
        } else {
            synchronized(workLock) {
                if (isVideo) {
                    exoDemandQueue.add(chunkIndex)
                } else {
                    audioDemandQueue.add(chunkIndex)
                }
                workLock.notifyAll()
            }
            created
        }
        return runCatching { targetFuture.get() }.getOrNull()
    }

    private fun expectedLengthForChunk(chunkIndex: Long): Int {
        val start = chunkIndex * CHUNK_SIZE
        if (start >= totalSizeBytes) return 0
        return minOf(CHUNK_SIZE.toLong(), totalSizeBytes - start).toInt()
    }

    private fun hasChunkCached(chunkIndex: Long): Boolean = synchronized(cacheLock) {
        ramCache.containsKey(chunkIndex) || diskChunks[chunkIndex]?.isFile == true
    }

    private fun pickNextJob(): PickedJob? {
        synchronized(workLock) {
            if (!running.get() || totalChunks <= 0L) return null

            // Priority 0: urgent video (ExoPlayer) demand misses
            val exoIt = exoDemandQueue.iterator()
            while (exoIt.hasNext()) {
                val c = exoIt.next()
                exoIt.remove()
                val fut = inFlight[c] ?: continue
                if (fut.isDone || hasChunkCached(c) || activeFetchChunks.contains(c)) continue
                activeFetchChunks.add(c)
                return PickedJob(c, fut, "exo")
            }

            // Priority 1: immediate video lookahead (next 4 MiB ahead of anchor)
            val anchor = currentVideoAnchorChunk()
            val immediateEnd = minOf(totalChunks - 1L, anchor + IMMEDIATE_LOOKAHEAD_CHUNKS - 1L)
            for (c in anchor..immediateEnd) {
                if (hasChunkCached(c) || activeFetchChunks.contains(c) || inFlight.containsKey(c)) continue
                val fut = CompletableFuture<ByteArray?>()
                val existing = inFlight.putIfAbsent(c, fut)
                if (existing == null) {
                    activeFetchChunks.add(c)
                    return PickedJob(c, fut, "imm")
                }
            }

            // Priority 2: audio extractor demand misses
            val audioIt = audioDemandQueue.iterator()
            while (audioIt.hasNext()) {
                val c = audioIt.next()
                audioIt.remove()
                val fut = inFlight[c] ?: continue
                if (fut.isDone || hasChunkCached(c) || activeFetchChunks.contains(c)) continue
                activeFetchChunks.add(c)
                return PickedJob(c, fut, "audio")
            }

            // Priority 3: sequential background prefetch up to prefetchAheadChunks
            val prefetchStart = (anchor + IMMEDIATE_LOOKAHEAD_CHUNKS).coerceAtMost(totalChunks - 1L)
            val prefetchEnd = minOf(totalChunks - 1L, anchor + prefetchAheadChunks)
            if (prefetchStart <= prefetchEnd) {
                for (c in prefetchStart..prefetchEnd) {
                    if (hasChunkCached(c) || activeFetchChunks.contains(c) || inFlight.containsKey(c)) continue
                    val fut = CompletableFuture<ByteArray?>()
                    val existing = inFlight.putIfAbsent(c, fut)
                    if (existing == null) {
                        activeFetchChunks.add(c)
                        return PickedJob(c, fut, "pf")
                    }
                }
            }

            return null
        }
    }

    private fun workerLoop(workerIdx: Int) {
        while (running.get()) {
            val job = pickNextJob()
            if (job == null) {
                synchronized(workLock) {
                    if (running.get()) {
                        runCatching { workLock.wait(150L) }
                    }
                }
                continue
            }

            var data: ByteArray? = null
            try {
                if (running.get()) {
                    val media = ensureWorkerMedia(workerIdx)
                    if (media == null) {
                        sleepWorker(300L)
                    } else {
                        data = readExactChunk(media, job.chunkIndex)
                        if (data != null && running.get()) {
                            recordDownloadedBytes(data.size.toLong())
                            storeChunk(job.chunkIndex, data)
                        } else if (running.get()) {
                            Log.w(TAG, "Chunk ${job.chunkIndex} (${job.priorityLabel}) incomplete/empty; reconnecting worker $workerIdx")
                            closeWorkerMedia(workerIdx)
                        }
                    }
                }
            } catch (t: Throwable) {
                if (running.get()) {
                    Log.w(TAG, "Chunk ${job.chunkIndex} (${job.priorityLabel}) fetch failed on worker $workerIdx: ${t.message}")
                    closeWorkerMedia(workerIdx)
                }
                data = null
            } finally {
                synchronized(workLock) {
                    activeFetchChunks.remove(job.chunkIndex)
                    exoDemandQueue.remove(job.chunkIndex)
                    audioDemandQueue.remove(job.chunkIndex)
                }
                job.future.complete(data)
                inFlight.remove(job.chunkIndex, job.future)
            }

            maybeLogTelemetry()
        }
        closeWorkerMedia(workerIdx)
    }

    private fun sleepWorker(ms: Long) {
        if (!running.get()) return
        synchronized(workLock) {
            if (running.get()) {
                runCatching { workLock.wait(ms) }
            }
        }
    }

    private fun ensureWorkerMedia(workerIdx: Int): RandomAccessMedia? {
        synchronized(workerMedias) {
            workerMedias[workerIdx]?.let { return it }
        }
        val opened = runCatching {
            nasClient.openRandomAccess(mediaPath, totalSizeBytes)
        }.onFailure { err ->
            if (running.get()) {
                Log.w(TAG, "Worker $workerIdx openRandomAccess failed: ${err.message}")
            }
        }.getOrNull() ?: return null
        synchronized(workerMedias) {
            if (!running.get()) {
                runCatching { opened.close() }
                return null
            }
            workerMedias[workerIdx] = opened
        }
        return opened
    }

    private fun closeWorkerMedia(workerIdx: Int) {
        val m = synchronized(workerMedias) {
            workerMedias[workerIdx].also { workerMedias[workerIdx] = null }
        }
        if (m != null) {
            runCatching { m.close() }
        }
    }

    private fun readExactChunk(media: RandomAccessMedia, chunkIndex: Long): ByteArray? {
        val expected = expectedLengthForChunk(chunkIndex)
        if (expected <= 0) return null
        val buf = ByteArray(expected)
        val baseOffset = chunkIndex * CHUNK_SIZE
        val filled = media.readRangeExact(baseOffset, buf, 0, expected)
        if (filled != expected) {
            return null
        }
        return buf
    }

    private fun storeChunk(chunkIndex: Long, data: ByteArray) {
        val dst = File(sessionDir, "c_$chunkIndex.chk")
        val tmp = File(sessionDir, "c_$chunkIndex.tmp")
        val wroteDisk = runCatching {
            tmp.writeBytes(data)
            if (dst.exists()) dst.delete()
            if (!tmp.renameTo(dst)) {
                tmp.copyTo(dst, overwrite = true)
                tmp.delete()
            }
            true
        }.getOrDefault(false)

        synchronized(cacheLock) {
            ramCache[chunkIndex] = data
            if (wroteDisk && dst.isFile) {
                diskChunks[chunkIndex] = dst
                evictIfNeededLocked()
            }
        }
    }

    private fun evictIfNeededLocked() {
        if (diskChunks.size <= maxDiskChunks) return
        val anchor = currentVideoAnchorChunk()
        val protectStart = (anchor - 1L).coerceAtLeast(0L)
        val protectEnd = anchor + PROTECTED_AHEAD_CHUNKS
        val it = diskChunks.entries.iterator()
        while (diskChunks.size > maxDiskChunks && it.hasNext()) {
            val (idx, file) = it.next()
            if (idx in protectStart..protectEnd) continue
            if (inFlight.containsKey(idx)) continue
            it.remove()
            runCatching { file.delete() }
        }
    }

    private fun recordDownloadedBytes(bytes: Long) {
        val now = SystemClock.elapsedRealtime()
        synchronized(statsLock) {
            recentSamples.addLast(now to bytes)
            pruneOldSamplesLocked(now)
        }
    }

    private fun pruneOldSamplesLocked(nowMs: Long) {
        val cutoff = nowMs - SPEED_WINDOW_MS
        while (recentSamples.isNotEmpty() && recentSamples.first().first < cutoff) {
            recentSamples.removeFirst()
        }
    }

    fun snapshotStats(): StreamCacheStats {
        val now = SystemClock.elapsedRealtime()
        val bytesPerSec = synchronized(statsLock) {
            pruneOldSamplesLocked(now)
            var sum = 0L
            for (s in recentSamples) {
                sum += s.second
            }
            (sum * 1000L) / SPEED_WINDOW_MS
        }
        val anchor = currentVideoAnchorChunk()
        val endChunk = minOf(totalChunks - 1L, anchor + prefetchAheadChunks)
        var aheadChunks = 0L
        val totalCachedChunks: Long
        synchronized(cacheLock) {
            totalCachedChunks = diskChunks.size.toLong()
            if (totalChunks > 0L) {
                var c = anchor
                while (c <= endChunk) {
                    if (ramCache.containsKey(c) || diskChunks.containsKey(c)) {
                        aheadChunks++
                    } else {
                        break
                    }
                    c++
                }
            }
        }
        return StreamCacheStats(
            downloadBytesPerSec = bytesPerSec,
            cachedAheadBytes = aheadChunks * CHUNK_SIZE,
            cachedTotalBytes = totalCachedChunks * CHUNK_SIZE,
            prefetchTargetBytes = prefetchAheadChunks.toLong() * CHUNK_SIZE,
        )
    }

    private fun maybeLogTelemetry() {
        val now = SystemClock.elapsedRealtime()
        if (now - lastLogAtMs < LOG_INTERVAL_MS) return
        lastLogAtMs = now
        val stats = snapshotStats()
        val speedMbps = stats.downloadBytesPerSec / (1024.0 * 1024.0)
        val anchor = currentVideoAnchorChunk()
        val inFlightCount = inFlight.size
        Log.i(
            TAG,
            String.format(
                "speed=%.2f MB/s ahead=%dMiB total=%d/%dMiB anchor=%d hits=%d misses=%d inFlight=%d",
                speedMbps,
                stats.cachedAheadBytes / CHUNK_SIZE,
                stats.cachedTotalBytes / CHUNK_SIZE,
                maxDiskChunks,
                anchor,
                cacheHits.get(),
                cacheMisses.get(),
                inFlightCount,
            )
        )
    }

    override fun close() {
        if (!running.compareAndSet(true, false)) return
        synchronized(workLock) {
            workLock.notifyAll()
        }
        for (i in 0 until WORKER_COUNT) {
            closeWorkerMedia(i)
        }
        workers.forEach { runCatching { it.join(800L) } }
        synchronized(workLock) {
            exoDemandQueue.clear()
            audioDemandQueue.clear()
            activeFetchChunks.clear()
        }
        for ((_, fut) in inFlight) {
            fut.complete(null)
        }
        inFlight.clear()
        synchronized(cacheLock) {
            ramCache.clear()
            diskChunks.clear()
        }
        runCatching { sessionDir.deleteRecursively() }
        activeInstances.decrementAndGet()
    }
}
