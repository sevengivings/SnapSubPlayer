package com.snapsub.android.data

import kotlinx.serialization.Serializable
import java.util.UUID

@Serializable
enum class NasProtocol {
    SMB,
    WEBDAV,
}

@Serializable
data class NasServer(
    val id: String = UUID.randomUUID().toString(),
    val name: String,
    val protocol: NasProtocol,
    val host: String,
    val port: Int = defaultPortFor(protocol),
    val share: String = "",
    val basePath: String = "",
    val username: String = "",
    val password: String = "",
    val domain: String = "",
    val useHttps: Boolean = false,
) {
    companion object {
        fun defaultPortFor(protocol: NasProtocol): Int = when (protocol) {
            NasProtocol.SMB -> 445
            NasProtocol.WEBDAV -> 80
        }
    }
}

const val LOCAL_SERVER_ID = "__local__"
const val LOCAL_SERVER_NAME = "기기 내 비디오"

sealed class PlaybackTarget {
    abstract val title: String
    abstract val key: String

    data class Nas(
        val server: NasServer,
        val path: String,
        override val title: String,
    ) : PlaybackTarget() {
        override val key: String get() = "nas:${server.id}:$path"
    }

    data class Local(
        val uriString: String,
        override val title: String,
    ) : PlaybackTarget() {
        override val key: String get() = "local:$uriString"
    }
}

@Serializable
data class RecentMedia(
    val serverId: String,
    val serverName: String,
    val path: String,
    val title: String,
    val lastPositionMs: Long = 0L,
    val updatedAtMs: Long = System.currentTimeMillis(),
)

@Serializable
data class PlayerSettings(
    val lang: String = "auto",
    val targetLang: String = "ko",
    val style: String = "polite",
    val translateEnabled: Boolean = true,
    val apiUrl: String = "http://100.64.0.1:8080",
    val apiModel: String = "",
    val apiKey: String = "",
    val bilingual: Boolean = false,
    val fontSizeSp: Int = 20,
    val subtitleBottomPaddingDp: Int = 28,
    val lookaheadS: Double = 60.0,
    val useExistingSrt: Boolean = true,
    val asrThreads: Int = 4,
    val profileName: String = "없음",
    val vrSubDistanceM: Float = 3.5f,
    val vrSubPitchDeg: Float = -18.0f,
    val vrHeadFollow: Boolean = false,
    val vrQualityFilter: Int = 2,
    val vrSubEyeMode: Int = 0,
)

fun styleLabelKo(style: String): String = when (style) {
    "banmal" -> "반말"
    "strict-banmal" -> "완전 반말"
    else -> "존댓말"
}

fun nextKoreanStyle(style: String): String = when (style) {
    "polite" -> "banmal"
    "banmal" -> "strict-banmal"
    else -> "polite"
}

val VIDEO_EXTENSIONS = setOf(
    "mp4", "m4v", "mkv", "mov", "webm", "avi", "ts", "m2ts", "wmv", "flv", "3gp"
)

fun isVideoFileName(name: String): Boolean {
    val dot = name.lastIndexOf('.')
    if (dot < 0 || dot == name.lastIndex) return false
    return name.substring(dot + 1).lowercase() in VIDEO_EXTENSIONS
}

fun fileBaseNameWithoutExt(name: String): String {
    val dot = name.lastIndexOf('.')
    return if (dot > 0) name.substring(0, dot) else name
}
