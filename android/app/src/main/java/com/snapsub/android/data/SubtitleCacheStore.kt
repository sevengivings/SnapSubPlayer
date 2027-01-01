package com.snapsub.android.data

import android.content.ContentValues
import android.content.Context
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import com.snapsub.android.nativebridge.SrtExportResponse
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.io.File
import java.security.MessageDigest

@Serializable
data class SubtitleCacheMeta(
    val sourceLang: String,
    val title: String,
    val stem: String,
    val covered: List<List<Double>> = emptyList(),
    val updatedAtMs: Long = System.currentTimeMillis(),
)

data class CachedSubtitleData(
    val sourceLang: String,
    val translatedSrt: String,
    val originalSrt: String,
    val coveredJson: String,
)

data class SubtitleCacheSummary(
    val entryCount: Int,
    val totalBytes: Long,
)

object SubtitleCacheStore {
    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }

    private fun rootDir(context: Context): File =
        File(context.filesDir, "subtitles").apply { mkdirs() }

    private fun entryDir(context: Context, targetKey: String): File {
        val digest = MessageDigest.getInstance("SHA-256").digest(targetKey.toByteArray(Charsets.UTF_8))
        val hex = digest.take(8).joinToString("") { "%02x".format(it) }
        return File(rootDir(context), hex)
    }

    fun sanitizeStem(title: String): String {
        val base = fileBaseNameWithoutExt(title.trim())
            .replace(Regex("[\\\\/:*?\"<>|\\r\\n\\t]+"), "_")
            .trim()
            .trim('.')
        return base.ifEmpty { "subtitle" }.take(120)
    }

    fun hasCache(context: Context, targetKey: String): Boolean =
        File(entryDir(context, targetKey), "meta.json").isFile

    private fun countSrtCues(srt: String): Int =
        srt.lineSequence().count { it.contains(" --> ") }

    fun loadAsExport(context: Context, targetKey: String): SrtExportResponse? {
        val cached = load(context, targetKey) ?: return null
        val origCount = countSrtCues(cached.originalSrt)
        val trCount = countSrtCues(cached.translatedSrt)
        val total = maxOf(origCount, trCount)
        if (total <= 0) return null
        return SrtExportResponse(
            ok = true,
            sourceLang = cached.sourceLang,
            totalCues = total,
            translatedCues = trCount,
            translatedSrt = cached.translatedSrt.ifBlank { cached.originalSrt },
            translatedOnlySrt = cached.translatedSrt,
            originalSrt = cached.originalSrt,
        )
    }

    fun load(context: Context, targetKey: String): CachedSubtitleData? {
        val dir = entryDir(context, targetKey)
        val metaFile = File(dir, "meta.json")
        if (!metaFile.isFile) return null

        val meta = runCatching {
            json.decodeFromString<SubtitleCacheMeta>(metaFile.readText(Charsets.UTF_8))
        }.getOrNull() ?: return null

        val stem = sanitizeStem(meta.stem.ifBlank { meta.title })
        val lang = meta.sourceLang.trim().lowercase().ifEmpty { "ja" }
        val trFile = File(dir, "$stem.srt")
        val origFile = File(dir, "$stem.$lang.srt")

        val trContent = if (trFile.isFile) runCatching { trFile.readText(Charsets.UTF_8) }.getOrDefault("") else ""
        val origContent = if (origFile.isFile) runCatching { origFile.readText(Charsets.UTF_8) }.getOrDefault("") else ""
        if (trContent.isBlank() && origContent.isBlank()) return null

        return CachedSubtitleData(
            sourceLang = lang,
            translatedSrt = trContent,
            originalSrt = origContent,
            coveredJson = json.encodeToString(meta.covered),
        )
    }

    fun save(
        context: Context,
        targetKey: String,
        title: String,
        export: SrtExportResponse,
    ) {
        if (!export.ok || export.totalCues <= 0) return
        val dir = entryDir(context, targetKey).apply { mkdirs() }
        val stem = sanitizeStem(title)
        val lang = export.sourceLang.trim().lowercase().ifEmpty { "ja" }

        val origFile = File(dir, "$stem.$lang.srt")
        if (export.originalSrt.isNotBlank()) {
            writeAtomic(origFile, export.originalSrt)
        }

        val trFile = File(dir, "$stem.srt")
        if (export.translatedOnlySrt.isNotBlank()) {
            writeAtomic(trFile, export.translatedOnlySrt)
        } else if (trFile.exists()) {
            trFile.delete()
        }

        val meta = SubtitleCacheMeta(
            sourceLang = lang,
            title = title,
            stem = stem,
            covered = export.covered,
            updatedAtMs = System.currentTimeMillis(),
        )
        writeAtomic(File(dir, "meta.json"), json.encodeToString(meta))
    }

    fun summary(context: Context): SubtitleCacheSummary {
        val root = File(context.filesDir, "subtitles")
        if (!root.isDirectory) return SubtitleCacheSummary(0, 0L)
        val dirs = root.listFiles()?.filter { it.isDirectory }.orEmpty()
        var total = 0L
        var count = 0
        for (d in dirs) {
            if (File(d, "meta.json").isFile) count++
            d.listFiles()?.forEach { f ->
                if (f.isFile) total += f.length()
            }
        }
        return SubtitleCacheSummary(count, total)
    }

    fun delete(context: Context, targetKey: String): Boolean {
        val dir = entryDir(context, targetKey)
        return if (dir.exists()) dir.deleteRecursively() else false
    }

    fun clearAll(context: Context) {
        val root = File(context.filesDir, "subtitles")
        if (root.exists()) {
            root.deleteRecursively()
        }
    }

    fun exportToDownloads(
        context: Context,
        title: String,
        export: SrtExportResponse,
    ): List<String> {
        val stem = sanitizeStem(title)
        val lang = export.sourceLang.trim().lowercase().ifEmpty { "ja" }
        val hasDistinctTranslation = export.translatedCues > 0 &&
            export.translatedSrt.isNotBlank() &&
            export.translatedSrt.trim() != export.originalSrt.trim()

        val savedNames = mutableListOf<String>()
        if (hasDistinctTranslation) {
            val trName = "$stem.srt"
            writeToDownloadsSubfolder(context, trName, export.translatedSrt)
            savedNames.add(trName)
            if (export.originalSrt.isNotBlank()) {
                val origName = "$stem.$lang.srt"
                writeToDownloadsSubfolder(context, origName, export.originalSrt)
                savedNames.add(origName)
            }
        } else if (export.originalSrt.isNotBlank()) {
            val origName = "$stem.$lang.srt"
            writeToDownloadsSubfolder(context, origName, export.originalSrt)
            savedNames.add(origName)
        } else if (export.translatedSrt.isNotBlank()) {
            val trName = "$stem.srt"
            writeToDownloadsSubfolder(context, trName, export.translatedSrt)
            savedNames.add(trName)
        }
        return savedNames
    }

    private fun writeToDownloadsSubfolder(context: Context, fileName: String, content: String) {
        val bytes = content.toByteArray(Charsets.UTF_8)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val relativePath = "${Environment.DIRECTORY_DOWNLOADS}/SnapSubPlayer/"
            val resolver = context.contentResolver
            val collection = MediaStore.Downloads.EXTERNAL_CONTENT_URI
            runCatching {
                resolver.delete(
                    collection,
                    "${MediaStore.Downloads.DISPLAY_NAME} = ? AND ${MediaStore.Downloads.RELATIVE_PATH} = ?",
                    arrayOf(fileName, relativePath),
                )
            }
            val values = ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, fileName)
                put(MediaStore.Downloads.MIME_TYPE, "application/x-subrip")
                put(MediaStore.Downloads.RELATIVE_PATH, relativePath)
                put(MediaStore.Downloads.IS_PENDING, 1)
            }
            val uri = resolver.insert(collection, values)
                ?: throw IllegalStateException("다운로드 폴더에 파일을 생성하지 못했습니다: $fileName")
            resolver.openOutputStream(uri)?.use { out ->
                out.write(bytes)
                out.flush()
            } ?: throw IllegalStateException("파일 쓰기 스트림을 열지 못했습니다: $fileName")
            values.clear()
            values.put(MediaStore.Downloads.IS_PENDING, 0)
            resolver.update(uri, values, null, null)
        } else {
            @Suppress("DEPRECATION")
            val dir = File(
                Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
                "SnapSubPlayer",
            ).apply { mkdirs() }
            writeAtomic(File(dir, fileName), content)
        }
    }

    private fun writeAtomic(dst: File, content: String) {
        dst.parentFile?.mkdirs()
        val tmp = File(dst.parentFile, "${dst.name}.tmp")
        tmp.writeText(content, Charsets.UTF_8)
        if (dst.exists()) dst.delete()
        if (!tmp.renameTo(dst)) {
            tmp.copyTo(dst, overwrite = true)
            tmp.delete()
        }
    }
}
