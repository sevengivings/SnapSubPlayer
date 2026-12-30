package com.snapsub.android.model

import android.content.Context
import com.snapsub.android.nativebridge.PackInfo
import com.snapsub.android.nativebridge.SnapSubNative
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.TimeUnit

class ModelManager(context: Context) {
    private val modelsDir = File(context.filesDir, "models/tinyasr").apply { mkdirs() }
    private val json = Json { ignoreUnknownKeys = true }
    private val http = OkHttpClient.Builder()
        .connectTimeout(20, TimeUnit.SECONDS)
        .readTimeout(120, TimeUnit.SECONDS)
        .followRedirects(true)
        .build()

    fun vadFile(): File = File(modelsDir, "silero_vad.onnx")
    fun tinylidFile(): File = File(modelsDir, "tinylid.bin")

    fun packInfoFor(lang: String): PackInfo {
        val raw = SnapSubNative.nativePackForLangJson(lang)
        return runCatching { json.decodeFromString<PackInfo>(raw) }
            .getOrDefault(PackInfo(ok = false))
    }

    fun tzfFile(tzfName: String): File = File(modelsDir, tzfName)

    fun installedModelSummary(lang: String): String {
        val vadOk = vadFile().isFile
        val lidOk = tinylidFile().isFile
        val packOk = if (lang.equals("auto", ignoreCase = true)) {
            true
        } else {
            val info = packInfoFor(lang)
            info.tzfName?.let { tzfFile(it).isFile } == true
        }
        return when {
            vadOk && lidOk && packOk -> "설치 완료"
            else -> "자동 다운로드 필요"
        }
    }

    suspend fun ensureVad(onProgress: (String, Float) -> Unit = { _, _ -> }): File =
        ensureGzippedModel("silero_vad.onnx.gz", vadFile(), 100_000L, "Silero VAD", onProgress)

    suspend fun ensureTinylid(onProgress: (String, Float) -> Unit = { _, _ -> }): File =
        ensureGzippedModel("tinylid.bin.gz", tinylidFile(), 500_000L, "언어 감지기(tinylid)", onProgress)

    suspend fun ensureLanguagePack(
        lang: String,
        onProgress: (String, Float) -> Unit = { _, _ -> },
    ): Pair<PackInfo, File> = withContext(Dispatchers.IO) {
        val info = packInfoFor(lang)
        val packGz = info.packGz ?: throw IllegalArgumentException("지원하지 않는 언어 코드입니다: $lang")
        val tzfName = info.tzfName ?: packGz.removeSuffix(".gz")
        val dst = ensureGzippedModel(packGz, tzfFile(tzfName), 1_000_000L, "TinyASR 모델($tzfName)", onProgress)
        info to dst
    }

    private suspend fun ensureGzippedModel(
        gzName: String,
        dst: File,
        minBytes: Long,
        label: String,
        onProgress: (String, Float) -> Unit,
    ): File = withContext(Dispatchers.IO) {
        if (dst.isFile && dst.length() > minBytes) return@withContext dst

        val gzFile = File(modelsDir, "$gzName.tmp")
        try {
            downloadFile("$TINYASR_HF_BASE/$gzName", gzFile, label, onProgress)
            onProgress("$label 압축 해제 중...", 1f)
            val ok = SnapSubNative.nativeDecompressGzip(gzFile.absolutePath, dst.absolutePath)
            if (!ok) {
                val err = SnapSubNative.nativeLastError()
                throw IllegalStateException("$label 압축 해제 실패: $err")
            }
        } finally {
            gzFile.delete()
        }
        dst
    }

    private suspend fun downloadFile(
        url: String,
        dst: File,
        label: String,
        onProgress: (String, Float) -> Unit,
    ) = withContext(Dispatchers.IO) {
        dst.parentFile?.mkdirs()
        val part = File(dst.parentFile, "${dst.name}.part")
        part.delete()

        onProgress("$label 다운로드 중...", 0f)
        val req = Request.Builder()
            .url(url)
            .header("User-Agent", "SnapSubPlayer-Android/0.1")
            .build()

        http.newCall(req).execute().use { resp ->
            if (!resp.isSuccessful) {
                throw IllegalStateException("$label 다운로드 실패 (HTTP ${resp.code})")
            }
            val body = resp.body ?: throw IllegalStateException("$label 응답이 비어 있습니다.")
            val total = body.contentLength()
            body.byteStream().use { input ->
                FileOutputStream(part).use { output ->
                    val buf = ByteArray(64 * 1024)
                    var downloaded = 0L
                    var lastEmit = 0L
                    while (true) {
                        val n = input.read(buf)
                        if (n <= 0) break
                        output.write(buf, 0, n)
                        downloaded += n
                        val now = System.currentTimeMillis()
                        if (now - lastEmit >= 200L) {
                            val frac = if (total > 0L) (downloaded.toFloat() / total.toFloat()).coerceIn(0f, 1f) else 0f
                            val dlMb = downloaded / (1024.0 * 1024.0)
                            val txt = if (total > 0L) {
                                val totMb = total / (1024.0 * 1024.0)
                                "$label: %.1f / %.1f MiB".format(dlMb, totMb)
                            } else {
                                "$label: %.1f MiB".format(dlMb)
                            }
                            onProgress(txt, frac)
                            lastEmit = now
                        }
                    }
                    output.flush()
                }
            }
        }
        if (dst.exists()) dst.delete()
        if (!part.renameTo(dst)) {
            part.copyTo(dst, overwrite = true)
            part.delete()
        }
    }

    companion object {
        private const val TINYASR_HF_BASE =
            "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models"
    }
}
