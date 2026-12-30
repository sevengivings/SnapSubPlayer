package com.snapsub.android.nativebridge

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class SupportedLanguageInfo(
    val code: String,
    @SerialName("display_name") val displayName: String,
    @SerialName("pack_gz") val packGz: String,
    @SerialName("tzf_name") val tzfName: String,
    @SerialName("is_cjk") val isCjk: Boolean,
)

@Serializable
data class PackInfo(
    val ok: Boolean,
    val code: String? = null,
    @SerialName("display_name") val displayName: String? = null,
    @SerialName("pack_gz") val packGz: String? = null,
    @SerialName("tzf_name") val tzfName: String? = null,
    @SerialName("is_cjk") val isCjk: Boolean = false,
)

@Serializable
data class DetectLangResponse(
    val ok: Boolean,
    val lang: String? = null,
    val confidence: Float = 0f,
    val error: String? = null,
)

@Serializable
data class ApiTestResponse(
    val ok: Boolean,
    val message: String,
    val model: String? = null,
    val models: List<String> = emptyList(),
)

@Serializable
data class WindowProcessResponse(
    val ok: Boolean,
    val inserted: Int = 0,
    val translated: Int = 0,
    val cancelled: Boolean = false,
    val error: String? = null,
)

@Serializable
data class ActiveSubtitleDto(
    val visible: Boolean = false,
    val id: Long? = null,
    val original: String = "",
    val translated: String? = null,
    @SerialName("total_cues") val totalCues: Int = 0,
    @SerialName("translated_cues") val translatedCues: Int = 0,
    @SerialName("pending_translations") val pendingTranslations: Int = 0,
    @SerialName("translate_error") val translateError: String? = null,
)

@Serializable
data class SrtExportResponse(
    val ok: Boolean = false,
    @SerialName("source_lang") val sourceLang: String = "ja",
    @SerialName("total_cues") val totalCues: Int = 0,
    @SerialName("translated_cues") val translatedCues: Int = 0,
    @SerialName("translated_srt") val translatedSrt: String = "",
    @SerialName("translated_only_srt") val translatedOnlySrt: String = "",
    @SerialName("original_srt") val originalSrt: String = "",
    val covered: List<List<Double>> = emptyList(),
)

@Serializable
data class ProfileSummaryDto(
    val name: String,
    val terms: Int = 0,
    val corrections: Int = 0,
    val filters: Int = 0,
)

@Serializable
data class ProfilesParseResponse(
    val ok: Boolean = false,
    val profiles: List<ProfileSummaryDto> = emptyList(),
    val error: String? = null,
)

@Serializable
data class SessionInitPayload(
    @SerialName("tzf_path") val tzfPath: String? = null,
    @SerialName("vad_path") val vadPath: String? = null,
    @SerialName("source_lang") val sourceLang: String,
    @SerialName("target_lang") val targetLang: String = "ko",
    val style: String = "polite",
    val threads: Int = 4,
    val beam: Int = 4,
    val translate: Boolean = false,
    @SerialName("api_url") val apiUrl: String? = null,
    @SerialName("api_model") val apiModel: String? = null,
    @SerialName("api_key") val apiKey: String? = null,
    @SerialName("context_terms") val contextTerms: List<String> = emptyList(),
    @SerialName("profile_json") val profileJson: String? = null,
    @SerialName("profile_name") val profileName: String? = null,
)

object SnapSubNative {
    init {
        System.loadLibrary("snapsub_android")
    }

    external fun nativeGetSupportedLanguagesJson(): String
    external fun nativePackForLangJson(lang: String): String
    external fun nativeDecompressGzip(srcPath: String, dstPath: String): Boolean
    external fun nativeDetectLanguage(tinylidPath: String, vadPath: String, pcm: FloatArray): String
    external fun nativeTestApiConnection(apiUrl: String, apiKey: String): String
    external fun nativeParseProfilesSummaryJson(rawJson: String): String
    external fun nativeCreateSession(configJson: String): Long
    external fun nativeLoadSrtContent(handle: Long, translatedSrt: String, originalSrt: String): Int
    external fun nativeLoadPartialCache(
        handle: Long,
        translatedSrt: String,
        originalSrt: String,
        coveredJson: String,
    ): Int
    external fun nativeExportSrtJson(handle: Long): String
    external fun nativeTranscribeWindow(
        handle: Long,
        pcm: FloatArray,
        offsetS: Double,
        windowEndS: Double,
        expectedGen: Long,
    ): String
    external fun nativeTranslateRange(
        handle: Long,
        startS: Double,
        endS: Double,
        expectedGen: Long,
    ): String
    external fun nativeBumpGeneration(handle: Long): Long
    external fun nativeIsRangeCovered(handle: Long, startS: Double, endS: Double): Boolean
    external fun nativeNextUncoveredFrom(handle: Long, t: Double): Double
    external fun nativeCoveredAheadOf(handle: Long, t: Double): Double
    external fun nativeGetActiveSubtitleJson(handle: Long, posS: Double): String
    external fun nativeUpdateStyle(handle: Long, style: String)
    external fun nativeDestroySession(handle: Long)
    external fun nativeLastError(): String
}
