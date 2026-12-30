package com.snapsub.android.audio

import android.content.Context
import android.media.AudioFormat
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.net.Uri
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.floor

object AndroidAudioExtractor {
    const val TARGET_SAMPLE_RATE = 16_000

    suspend fun extractSamplePcm(
        context: Context,
        url: String,
        startS: Double = 0.0,
        durationS: Double = 12.0,
    ): FloatArray {
        val targetSamples = (durationS * TARGET_SAMPLE_RATE).toInt().coerceAtLeast(TARGET_SAMPLE_RATE)
        val collected = FloatArray(targetSamples)
        var written = 0

        decodePcm16kMono(context = context, url = url, startS = startS, endS = startS + durationS) { chunk, _ ->
            val copy = minOf(chunk.size, targetSamples - written)
            if (copy > 0) {
                System.arraycopy(chunk, 0, collected, written, copy)
                written += copy
            }
            written < targetSamples
        }

        return if (written == collected.size) collected else collected.copyOf(written)
    }

    suspend fun decodeWindows(
        context: Context,
        url: String,
        startS: Double,
        windowS: Double = 4.0,
        stepS: Double = 2.0,
        onWindow: suspend (pcm: FloatArray, offsetS: Double, windowEndS: Double) -> Boolean,
    ) {
        val windowSamples = (windowS * TARGET_SAMPLE_RATE).toInt().coerceAtLeast(TARGET_SAMPLE_RATE)
        val stepSamples = (stepS * TARGET_SAMPLE_RATE).toInt().coerceAtLeast(TARGET_SAMPLE_RATE / 2)
        var rolling = FloatArray(0)
        var rollingOffsetS = startS

        decodePcm16kMono(context = context, url = url, startS = startS, endS = null) { chunk, _ ->
            if (chunk.isNotEmpty()) {
                val merged = FloatArray(rolling.size + chunk.size)
                System.arraycopy(rolling, 0, merged, 0, rolling.size)
                System.arraycopy(chunk, 0, merged, rolling.size, chunk.size)
                rolling = merged
            }

            while (rolling.size >= windowSamples) {
                val win = rolling.copyOf(windowSamples)
                val winStart = rollingOffsetS
                val winEnd = winStart + windowS
                val keepGoing = onWindow(win, winStart, winEnd)
                if (!keepGoing) return@decodePcm16kMono false

                val drop = stepSamples.coerceAtMost(rolling.size)
                rolling = rolling.copyOfRange(drop, rolling.size)
                rollingOffsetS += drop.toDouble() / TARGET_SAMPLE_RATE.toDouble()
            }
            true
        }

        if (rolling.size > TARGET_SAMPLE_RATE / 2) {
            val winEnd = rollingOffsetS + rolling.size.toDouble() / TARGET_SAMPLE_RATE.toDouble()
            onWindow(rolling, rollingOffsetS, winEnd)
        }
    }

    private suspend fun decodePcm16kMono(
        context: Context,
        url: String,
        startS: Double,
        endS: Double?,
        onChunk: suspend (samples: FloatArray, startTimeS: Double) -> Boolean,
    ) {
        val extractor = MediaExtractor()
        var codec: MediaCodec? = null
        try {
            if (url.startsWith("content://")) {
                extractor.setDataSource(context, Uri.parse(url), null)
            } else {
                extractor.setDataSource(url)
            }
            var audioTrackIndex = -1
            var trackFormat: MediaFormat? = null
            for (i in 0 until extractor.trackCount) {
                val fmt = extractor.getTrackFormat(i)
                val mime = fmt.getString(MediaFormat.KEY_MIME).orEmpty()
                if (mime.startsWith("audio/")) {
                    audioTrackIndex = i
                    trackFormat = fmt
                    break
                }
            }
            if (audioTrackIndex < 0 || trackFormat == null) {
                throw IllegalStateException("영상 파일에 오디오 트랙이 없습니다.")
            }

            val mime = trackFormat.getString(MediaFormat.KEY_MIME)!!
            extractor.selectTrack(audioTrackIndex)
            if (startS > 0.05) {
                extractor.seekTo((startS * 1_000_000.0).toLong(), MediaExtractor.SEEK_TO_PREVIOUS_SYNC)
            }

            codec = MediaCodec.createDecoderByType(mime)
            codec.configure(trackFormat, null, null, 0)
            codec.start()

            var sampleRate = trackFormat.getInteger(MediaFormat.KEY_SAMPLE_RATE)
            var channels = trackFormat.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
            var pcmEncoding = if (trackFormat.containsKey(MediaFormat.KEY_PCM_ENCODING)) {
                trackFormat.getInteger(MediaFormat.KEY_PCM_ENCODING)
            } else {
                AudioFormat.ENCODING_PCM_16BIT
            }

            val info = MediaCodec.BufferInfo()
            var inputDone = false
            var outputDone = false
            val endUs = endS?.let { (it * 1_000_000.0).toLong() }
            val startUs = (startS * 1_000_000.0).toLong()

            while (!outputDone) {
                currentCoroutineContext().ensureActive()

                if (!inputDone) {
                    val inIdx = codec.dequeueInputBuffer(10_000)
                    if (inIdx >= 0) {
                        val inBuf = codec.getInputBuffer(inIdx)!!
                        val read = extractor.readSampleData(inBuf, 0)
                        if (read < 0) {
                            codec.queueInputBuffer(inIdx, 0, 0, 0L, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                            inputDone = true
                        } else {
                            val ptsUs = extractor.sampleTime
                            codec.queueInputBuffer(inIdx, 0, read, ptsUs, 0)
                            extractor.advance()
                            if (endUs != null && ptsUs > endUs + 500_000L) {
                                inputDone = true
                                val eosIdx = codec.dequeueInputBuffer(10_000)
                                if (eosIdx >= 0) {
                                    codec.queueInputBuffer(eosIdx, 0, 0, 0L, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                                }
                            }
                        }
                    }
                }

                val outIdx = codec.dequeueOutputBuffer(info, 10_000)
                when {
                    outIdx == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                        val fmt = codec.outputFormat
                        sampleRate = fmt.getInteger(MediaFormat.KEY_SAMPLE_RATE)
                        channels = fmt.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
                        pcmEncoding = if (fmt.containsKey(MediaFormat.KEY_PCM_ENCODING)) {
                            fmt.getInteger(MediaFormat.KEY_PCM_ENCODING)
                        } else {
                            AudioFormat.ENCODING_PCM_16BIT
                        }
                    }
                    outIdx >= 0 -> {
                        if ((info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) {
                            outputDone = true
                        }
                        val outBuf = codec.getOutputBuffer(outIdx)
                        if (outBuf != null && info.size > 0) {
                            outBuf.position(info.offset)
                            outBuf.limit(info.offset + info.size)
                            val mono = pcmBufferToMonoFloat(outBuf, channels, pcmEncoding)
                            val resampled = resampleLinear(mono, sampleRate, TARGET_SAMPLE_RATE)

                            val bufStartUs = info.presentationTimeUs
                            val bufDurUs = (resampled.size.toLong() * 1_000_000L) / TARGET_SAMPLE_RATE
                            if (bufStartUs + bufDurUs >= startUs) {
                                val skipSamples = if (bufStartUs < startUs) {
                                    (((startUs - bufStartUs) * TARGET_SAMPLE_RATE) / 1_000_000L)
                                        .toInt()
                                        .coerceIn(0, resampled.size)
                                } else {
                                    0
                                }
                                val slice = if (skipSamples > 0) {
                                    resampled.copyOfRange(skipSamples, resampled.size)
                                } else {
                                    resampled
                                }
                                if (slice.isNotEmpty()) {
                                    val chunkStartS = maxOf(startUs, bufStartUs).toDouble() / 1_000_000.0
                                    val keepGoing = onChunk(slice, chunkStartS)
                                    if (!keepGoing) {
                                        codec.releaseOutputBuffer(outIdx, false)
                                        return
                                    }
                                }
                            }
                        }
                        codec.releaseOutputBuffer(outIdx, false)
                    }
                }
            }
        } finally {
            runCatching { codec?.stop() }
            runCatching { codec?.release() }
            runCatching { extractor.release() }
        }
    }

    private fun pcmBufferToMonoFloat(buf: ByteBuffer, channels: Int, encoding: Int): FloatArray {
        val ch = channels.coerceAtLeast(1)
        buf.order(ByteOrder.LITTLE_ENDIAN)
        return if (encoding == AudioFormat.ENCODING_PCM_FLOAT) {
            val floatBuf = buf.asFloatBuffer()
            val totalFloats = floatBuf.remaining()
            val frames = totalFloats / ch
            val out = FloatArray(frames)
            for (i in 0 until frames) {
                var sum = 0f
                for (c in 0 until ch) {
                    sum += floatBuf.get(i * ch + c)
                }
                out[i] = (sum / ch).coerceIn(-1f, 1f)
            }
            out
        } else {
            val shortBuf = buf.asShortBuffer()
            val totalShorts = shortBuf.remaining()
            val frames = totalShorts / ch
            val out = FloatArray(frames)
            for (i in 0 until frames) {
                var sum = 0f
                for (c in 0 until ch) {
                    sum += shortBuf.get(i * ch + c) / 32768f
                }
                out[i] = (sum / ch).coerceIn(-1f, 1f)
            }
            out
        }
    }

    private fun resampleLinear(input: FloatArray, srcRate: Int, dstRate: Int): FloatArray {
        if (input.isEmpty() || srcRate <= 0 || srcRate == dstRate) return input
        val ratio = srcRate.toDouble() / dstRate.toDouble()
        val outLen = floor(input.size.toDouble() / ratio).toInt().coerceAtLeast(1)
        val out = FloatArray(outLen)
        for (i in 0 until outLen) {
            val pos = i * ratio
            val idx = pos.toInt()
            val frac = (pos - idx).toFloat()
            val a = input[idx.coerceAtMost(input.lastIndex)]
            val b = input[(idx + 1).coerceAtMost(input.lastIndex)]
            out[i] = a + (b - a) * frac
        }
        return out
    }
}
