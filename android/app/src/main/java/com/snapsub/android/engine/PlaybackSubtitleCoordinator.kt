package com.snapsub.android.engine

import android.content.Context
import android.net.Uri
import com.snapsub.android.audio.AndroidAudioExtractor
import com.snapsub.android.data.AppPreferences
import com.snapsub.android.data.PlaybackTarget
import com.snapsub.android.data.PlayerSettings
import com.snapsub.android.data.SubtitleCacheStore
import com.snapsub.android.data.fileBaseNameWithoutExt
import com.snapsub.android.model.ModelManager
import com.snapsub.android.nas.NasClient
import com.snapsub.android.nas.createNasClient
import com.snapsub.android.nas.joinNasPath
import com.snapsub.android.nas.parentNasPath
import com.snapsub.android.nativebridge.ActiveSubtitleDto
import com.snapsub.android.nativebridge.DetectLangResponse
import com.snapsub.android.nativebridge.SessionInitPayload
import com.snapsub.android.nativebridge.SnapSubNative
import com.snapsub.android.nativebridge.SrtExportResponse
import com.snapsub.android.nativebridge.WindowProcessResponse
import com.snapsub.android.proxy.LocalRangeProxyServer
import com.snapsub.android.proxy.StreamCacheStats
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.io.Closeable
import java.io.File
import java.util.concurrent.atomic.AtomicLong

data class SubtitleUiState(
    val ready: Boolean = false,
    val sessionReady: Boolean = false,
    val proxyUrl: String? = null,
    val statusText: String = "연결 준비 중...",
    val downloadProgress: Float? = null,
    val detectedLang: String? = null,
    val errorText: String? = null,
    val bufferAheadS: Double = 0.0,
    val activeSubtitle: ActiveSubtitleDto = ActiveSubtitleDto(),
    val bilingual: Boolean = false,
    val fontSizeSp: Int = 20,
    val subtitleBottomPaddingDp: Int = 28,
    val style: String = "polite",
    val hasTranslator: Boolean = false,
    val hasAsr: Boolean = false,
    val usingSidecarSrt: Boolean = false,
    val totalCues: Int = 0,
    val translatedCues: Int = 0,
    val restoredTranslatedCues: Int = 0,
    val pendingTranslations: Int = 0,
    val streamStats: StreamCacheStats? = null,
)

class PlaybackSubtitleCoordinator(
    private val context: Context,
    private val target: PlaybackTarget,
    initialSettings: PlayerSettings,
    initialResumePositionMs: Long = 0L,
) : Closeable {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }
    private val modelManager = ModelManager(context)

    private var nasClient: NasClient? = null
    private var proxyServer: LocalRangeProxyServer? = null
    private var mediaSourceUrl: String? = null
    private var audioSourceUrl: String? = null
    private val nativeHandle = AtomicLong(0L)
    private var currentGen = 1L
    private var currentSettings = initialSettings
    private var hasAsr = false
    private var usingSidecar = false
    private var lastSavedSignature: Pair<Int, Int> = 0 to 0

    @Volatile
    private var currentPositionS: Double = (initialResumePositionMs / 1000.0).coerceAtLeast(0.0)

    @Volatile
    private var lookaheadCursorS: Double = -1.0

    @Volatile
    private var cacheDiscarded: Boolean = false

    private var lookaheadJob: Job? = null
    private var seekDebounceJob: Job? = null
    private var overlayPollJob: Job? = null
    private var autoSaveJob: Job? = null
    private var streamStatsJob: Job? = null

    private val _state = MutableStateFlow(
        SubtitleUiState(
            bilingual = initialSettings.bilingual,
            fontSizeSp = initialSettings.fontSizeSp,
            subtitleBottomPaddingDp = initialSettings.subtitleBottomPaddingDp,
            style = initialSettings.style,
            hasTranslator = false,
        )
    )
    val state: StateFlow<SubtitleUiState> = _state.asStateFlow()

    fun start() {
        scope.launch {
            try {
                val sourceUrl: String
                val sidecar: Triple<String?, String?, String?>
                when (target) {
                    is PlaybackTarget.Nas -> {
                        _state.value = _state.value.copy(statusText = "NAS 연결 중...")
                        val client = createNasClient(target.server)
                        nasClient = client

                        val fileSize = client.openRandomAccess(target.path).use { it.sizeBytes }
                        val cacheDir = File(context.cacheDir, "media_stream_cache")
                        val proxy = LocalRangeProxyServer(cacheDir, client, target.path, fileSize)
                        proxyServer = proxy
                        sourceUrl = proxy.url
                        audioSourceUrl = proxy.audioUrl
                        startStreamStatsPoller(proxy)

                        sidecar = if (currentSettings.useExistingSrt) {
                            discoverSidecarSrts(client, target.path, currentSettings.lang, currentSettings.targetLang)
                        } else {
                            Triple(null, null, null)
                        }
                    }
                    is PlaybackTarget.Local -> {
                        _state.value = _state.value.copy(statusText = "로컬 비디오 여는 중...")
                        val uri = Uri.parse(target.uriString)
                        try {
                            val pfd = context.contentResolver.openFileDescriptor(uri, "r")
                                ?: throw IllegalStateException("파일에 접근할 수 없습니다. 파일 선택기에서 다시 열어 주세요.")
                            pfd.close()
                        } catch (_: SecurityException) {
                            throw IllegalStateException("파일 접근 권한이 만료되었습니다. 파일 선택기에서 다시 열어 주세요.")
                        }
                        sourceUrl = target.uriString
                        audioSourceUrl = target.uriString
                        sidecar = Triple(null, null, null)
                    }
                }
                mediaSourceUrl = sourceUrl
                val (trSrt, origSrt, origLangHint) = sidecar
                val cachedSub = if (trSrt == null && origSrt == null) {
                    runCatching { SubtitleCacheStore.load(context, target.key) }.getOrNull()
                } else null

                // Publish media URL immediately so video can buffer & start playing
                _state.value = _state.value.copy(
                    ready = true,
                    proxyUrl = sourceUrl,
                    statusText = when {
                        trSrt != null -> "기존 자막 로드 중..."
                        origSrt != null -> "원문 자막 로드 중..."
                        cachedSub != null -> "캐시 자막 복원 준비 중..."
                        else -> "음성 모델 준비 중..."
                    },
                )

                val vadFile = if (trSrt == null && origSrt == null) {
                    modelManager.ensureVad { label, frac ->
                        _state.value = _state.value.copy(
                            statusText = label,
                            downloadProgress = frac.takeIf { it > 0f && it < 1f },
                        )
                    }
                } else null

                val sourceLang = when {
                    origLangHint != null -> origLangHint
                    trSrt != null -> currentSettings.lang.takeIf { !it.equals("auto", ignoreCase = true) } ?: "ja"
                    currentSettings.lang.equals("auto", ignoreCase = true) &&
                        cachedSub != null && cachedSub.sourceLang.isNotBlank() -> cachedSub.sourceLang
                    currentSettings.lang.equals("auto", ignoreCase = true) -> {
                        val lidFile = modelManager.ensureTinylid { label, frac ->
                            _state.value = _state.value.copy(
                                statusText = label,
                                downloadProgress = frac.takeIf { it > 0f && it < 1f },
                            )
                        }
                        _state.value = _state.value.copy(
                            statusText = "언어 자동 감지 중...",
                            downloadProgress = null,
                        )
                        val sampleOffsets = listOf(0.0, 60.0, 180.0)
                        var bestLang: String? = null
                        var bestConfidence = 0f
                        val audioUrl = audioSourceUrl ?: sourceUrl
                        for ((idx, offsetS) in sampleOffsets.withIndex()) {
                            val sample = runCatching {
                                AndroidAudioExtractor.extractSamplePcm(context, audioUrl, offsetS, 15.0)
                            }.getOrDefault(FloatArray(0))
                            if (sample.size < AndroidAudioExtractor.TARGET_SAMPLE_RATE) {
                                if (idx > 0) break else continue
                            }
                            val rawDetect = SnapSubNative.nativeDetectLanguage(
                                lidFile.absolutePath,
                                vadFile!!.absolutePath,
                                sample
                            )
                            val parsed = runCatching {
                                json.decodeFromString<DetectLangResponse>(rawDetect)
                            }.getOrNull()
                            if (parsed?.ok == true && !parsed.lang.isNullOrBlank()) {
                                if (parsed.confidence > bestConfidence) {
                                    bestConfidence = parsed.confidence
                                    bestLang = parsed.lang
                                }
                                if (parsed.confidence >= 0.65f) {
                                    break
                                }
                            }
                        }
                        if (bestLang != null && bestConfidence >= 0.45f) bestLang else "ja"
                    }
                    else -> currentSettings.lang
                }

                val usableCache = if (cachedSub != null) {
                    if (isSameLanguage(cachedSub.sourceLang, sourceLang)) {
                        cachedSub
                    } else {
                        runCatching { SubtitleCacheStore.delete(context, target.key) }
                        null
                    }
                } else null

                val sameLanguage = isSameLanguage(sourceLang, currentSettings.targetLang)
                val useTranslator = currentSettings.translateEnabled &&
                    currentSettings.apiUrl.isNotBlank() &&
                    !sameLanguage

                val tzfFile = if (trSrt == null && origSrt == null) {
                    val (_, tzf) = modelManager.ensureLanguagePack(sourceLang) { label, frac ->
                        _state.value = _state.value.copy(
                            statusText = label,
                            downloadProgress = frac.takeIf { it > 0f && it < 1f },
                        )
                    }
                    tzf
                } else null

                _state.value = _state.value.copy(
                    statusText = "음성 인식 엔진 로드 중 ($sourceLang)...",
                    downloadProgress = null,
                )

                hasAsr = tzfFile != null && vadFile != null
                val selectedProfile = currentSettings.profileName.trim().takeIf { it.isNotEmpty() && it != "없음" }
                val profileRawJson = if (selectedProfile != null) {
                    AppPreferences.loadProfilesJson(context)
                } else null
                val initPayload = SessionInitPayload(
                    tzfPath = tzfFile?.absolutePath,
                    vadPath = vadFile?.absolutePath,
                    sourceLang = sourceLang,
                    targetLang = currentSettings.targetLang,
                    style = currentSettings.style,
                    threads = currentSettings.asrThreads,
                    beam = 4,
                    translate = useTranslator && trSrt == null,
                    apiUrl = currentSettings.apiUrl.trim().takeIf { useTranslator && trSrt == null && it.isNotEmpty() },
                    apiModel = currentSettings.apiModel.trim().takeIf { it.isNotEmpty() },
                    apiKey = currentSettings.apiKey.trim().takeIf { it.isNotEmpty() },
                    profileJson = profileRawJson,
                    profileName = selectedProfile,
                )

                val handle = SnapSubNative.nativeCreateSession(json.encodeToString(initPayload))
                if (handle == 0L) {
                    val err = SnapSubNative.nativeLastError().ifBlank { "네이티브 세션 생성 실패" }
                    _state.value = _state.value.copy(errorText = err, statusText = "오류")
                    return@launch
                }
                nativeHandle.set(handle)

                usingSidecar = trSrt != null || origSrt != null
                if (usingSidecar) {
                    val count = SnapSubNative.nativeLoadSrtContent(
                        handle,
                        trSrt.orEmpty(),
                        origSrt.orEmpty()
                    )
                    _state.value = _state.value.copy(
                        sessionReady = true,
                        downloadProgress = null,
                        detectedLang = sourceLang,
                        usingSidecarSrt = true,
                        hasAsr = hasAsr,
                        hasTranslator = (useTranslator && trSrt == null) || (trSrt != null && origSrt != null),
                        statusText = when {
                            trSrt != null -> "자막 로드됨 (${count}줄)"
                            useTranslator -> "원문 자막 (${count}줄) · 번역 대기"
                            else -> "자막 로드됨 (${count}줄)"
                        },
                    )
                } else {
                    val restoredCount = if (usableCache != null) {
                        SnapSubNative.nativeLoadPartialCache(
                            handle,
                            usableCache.translatedSrt,
                            usableCache.originalSrt,
                            usableCache.coveredJson,
                        )
                    } else 0
                    val restoredTranslated = if (restoredCount > 0) {
                        exportCurrentSrt()?.translatedCues ?: 0
                    } else 0
                    if (restoredCount > 0) {
                        lastSavedSignature = restoredCount to restoredTranslated
                    }
                    _state.value = _state.value.copy(
                        sessionReady = true,
                        downloadProgress = null,
                        detectedLang = sourceLang,
                        usingSidecarSrt = false,
                        hasAsr = hasAsr,
                        hasTranslator = useTranslator,
                        restoredTranslatedCues = restoredTranslated,
                        statusText = if (restoredCount > 0) {
                            "캐시 자막 복원됨 ($sourceLang · ${restoredCount}줄)"
                        } else {
                            "초기 자막 생성 중 ($sourceLang)..."
                        },
                    )
                }

                startOverlayPoller(handle)
                if (!usingSidecar) {
                    startAutoCacheSaver(handle)
                }
                if (hasAsr) {
                    val resumePos = currentPositionS
                    val coveredAtResume = SnapSubNative.nativeIsRangeCovered(handle, resumePos, resumePos + 20.0)
                    val startFrom = if (!coveredAtResume) {
                        (SnapSubNative.nativeNextUncoveredFrom(handle, resumePos) - 4.0).coerceAtLeast(0.0)
                    } else {
                        SnapSubNative.nativeNextUncoveredFrom(handle, resumePos)
                    }
                    restartLookaheadFrom(startFrom)
                } else if (origSrt != null && trSrt == null && useTranslator) {
                    restartSidecarTranslationFrom(currentPositionS)
                }
            } catch (err: Exception) {
                _state.value = _state.value.copy(
                    errorText = err.message ?: err.toString(),
                    statusText = "연결 오류",
                )
            }
        }
    }

    fun updatePlaybackPosition(positionS: Double) {
        currentPositionS = positionS.coerceAtLeast(0.0)
    }

    fun onSeek(targetPositionS: Double) {
        currentPositionS = targetPositionS.coerceAtLeast(0.0)
        seekDebounceJob?.cancel()
        seekDebounceJob = scope.launch {
            delay(200L)
            val handle = nativeHandle.get()
            if (handle == 0L) return@launch
            if (hasAsr) {
                val covered = SnapSubNative.nativeIsRangeCovered(handle, targetPositionS, targetPositionS + 20.0)
                if (!covered) {
                    val nextUncovered = SnapSubNative.nativeNextUncoveredFrom(handle, targetPositionS)
                    val preRoll = (nextUncovered - 4.0).coerceAtLeast(0.0)
                    val alreadyDecodingHere = lookaheadJob?.isActive == true &&
                        lookaheadCursorS >= 0.0 &&
                        kotlin.math.abs(lookaheadCursorS - nextUncovered) <= 6.0
                    if (!alreadyDecodingHere) {
                        restartLookaheadFrom(preRoll)
                    }
                }
            } else if (_state.value.usingSidecarSrt && _state.value.hasTranslator) {
                restartSidecarTranslationFrom(targetPositionS)
            }
        }
    }

    fun toggleBilingual() {
        val next = !_state.value.bilingual
        currentSettings = currentSettings.copy(bilingual = next)
        _state.value = _state.value.copy(bilingual = next)
    }

    fun adjustFontSize(deltaSp: Int) {
        val next = (_state.value.fontSizeSp + deltaSp).coerceIn(14, 34)
        currentSettings = currentSettings.copy(fontSizeSp = next)
        _state.value = _state.value.copy(fontSizeSp = next)
    }

    fun adjustSubtitleBottomPadding(deltaDp: Int) {
        val next = (_state.value.subtitleBottomPaddingDp + deltaDp).coerceIn(8, 180)
        currentSettings = currentSettings.copy(subtitleBottomPaddingDp = next)
        _state.value = _state.value.copy(subtitleBottomPaddingDp = next)
    }

    fun setStyle(style: String) {
        currentSettings = currentSettings.copy(style = style)
        _state.value = _state.value.copy(style = style)
        val handle = nativeHandle.get()
        if (handle != 0L) {
            SnapSubNative.nativeUpdateStyle(handle, style)
        }
    }

    private fun startOverlayPoller(handle: Long) {
        overlayPollJob?.cancel()
        overlayPollJob = scope.launch {
            while (isActive && nativeHandle.get() == handle) {
                val pos = currentPositionS
                val raw = SnapSubNative.nativeGetActiveSubtitleJson(handle, pos)
                val dto = runCatching {
                    json.decodeFromString<ActiveSubtitleDto>(raw)
                }.getOrDefault(ActiveSubtitleDto())
                val ahead = SnapSubNative.nativeCoveredAheadOf(handle, pos)
                val prev = _state.value
                val nextError = when {
                    !dto.translateError.isNullOrBlank() -> "번역 경고: ${dto.translateError}"
                    prev.errorText?.startsWith("번역") == true -> null
                    else -> prev.errorText
                }
                if (dto != prev.activeSubtitle ||
                    kotlin.math.abs(ahead - prev.bufferAheadS) >= 0.5 ||
                    dto.totalCues != prev.totalCues ||
                    dto.translatedCues != prev.translatedCues ||
                    dto.pendingTranslations != prev.pendingTranslations ||
                    nextError != prev.errorText
                ) {
                    _state.value = prev.copy(
                        activeSubtitle = dto,
                        bufferAheadS = ahead,
                        totalCues = dto.totalCues,
                        translatedCues = dto.translatedCues,
                        pendingTranslations = dto.pendingTranslations,
                        errorText = nextError,
                    )
                }
                delay(50L)
            }
        }
    }

    private fun restartLookaheadFrom(startS: Double) {
        val handle = nativeHandle.get()
        val url = audioSourceUrl ?: mediaSourceUrl ?: return
        if (handle == 0L) return

        lookaheadJob?.cancel()
        currentGen = SnapSubNative.nativeBumpGeneration(handle)
        val myGen = currentGen
        val lookaheadS = if (target is PlaybackTarget.Nas) {
            minOf(currentSettings.lookaheadS, 24.0).coerceAtLeast(15.0)
        } else {
            currentSettings.lookaheadS.coerceAtLeast(20.0)
        }

        lookaheadJob = scope.launch {
            lookaheadCursorS = startS
            _state.value = _state.value.copy(
                statusText = "자막 생성 중 (${_state.value.detectedLang ?: ""})",
                errorText = null,
            )
            try {
                runCatching {
                    var decodeStart = startS
                    while (isActive && nativeHandle.get() == handle) {
                        var jumpTo: Double? = null
                        AndroidAudioExtractor.decodeWindows(
                            context = context,
                            url = url,
                            startS = decodeStart,
                            windowS = 4.0,
                            stepS = 2.0,
                        ) { pcm, offsetS, windowEndS ->
                            while (isActive && nativeHandle.get() == handle && offsetS > currentPositionS + lookaheadS) {
                                delay(250L)
                            }
                            if (!isActive || nativeHandle.get() != handle) return@decodeWindows false

                            if (SnapSubNative.nativeIsRangeCovered(handle, offsetS, windowEndS)) {
                                val nextUncovered = SnapSubNative.nativeNextUncoveredFrom(handle, windowEndS)
                                lookaheadCursorS = nextUncovered
                                if (nextUncovered > windowEndS + 15.0) {
                                    jumpTo = (nextUncovered - 2.0).coerceAtLeast(0.0)
                                    return@decodeWindows false
                                }
                                return@decodeWindows true
                            }

                            lookaheadCursorS = windowEndS
                            val raw = SnapSubNative.nativeTranscribeWindow(
                                handle,
                                pcm,
                                offsetS,
                                windowEndS,
                                myGen,
                            )
                            val res = runCatching {
                                json.decodeFromString<WindowProcessResponse>(raw)
                            }.getOrNull()
                            if (res == null || res.cancelled) {
                                return@decodeWindows false
                            }
                            if (!res.ok && !res.error.isNullOrBlank()) {
                                _state.value = _state.value.copy(errorText = "인식 경고: ${res.error}")
                            }
                            true
                        }
                        val nextTarget = jumpTo ?: break
                        decodeStart = nextTarget
                    }
                }.onFailure { err ->
                    if (isActive) {
                        _state.value = _state.value.copy(errorText = "오디오 추출 오류: ${err.message}")
                    }
                }
            } finally {
                if (currentGen == myGen) {
                    lookaheadCursorS = -1.0
                }
            }
        }
    }

    private fun restartSidecarTranslationFrom(startS: Double) {
        val handle = nativeHandle.get()
        if (handle == 0L) return
        lookaheadJob?.cancel()
        currentGen = SnapSubNative.nativeBumpGeneration(handle)
        val myGen = currentGen
        val lookaheadS = currentSettings.lookaheadS.coerceAtLeast(30.0)

        lookaheadJob = scope.launch {
            val raw = SnapSubNative.nativeTranslateRange(handle, startS, startS + lookaheadS, myGen)
            val res = runCatching {
                json.decodeFromString<WindowProcessResponse>(raw)
            }.getOrNull()
            if (res != null && !res.ok && !res.error.isNullOrBlank()) {
                _state.value = _state.value.copy(errorText = "번역 오류: ${res.error}")
            }
        }
    }

    private suspend fun discoverSidecarSrts(
        client: NasClient,
        videoPath: String,
        preferredLang: String,
        targetLang: String,
    ): Triple<String?, String?, String?> = withContext(Dispatchers.IO) {
        val parent = parentNasPath(videoPath) ?: ""
        val fileName = videoPath.substringAfterLast('/')
        val stem = fileBaseNameWithoutExt(fileName)

        val trPath = joinNasPath(parent, "$stem.srt")
        val trContent = client.readSmallTextFile(trPath)

        val candidateLangs = buildList {
            if (!preferredLang.equals("auto", ignoreCase = true) && preferredLang.isNotBlank()) {
                add(preferredLang.lowercase())
            }
            listOf("ja", "zh", "en", "ko", "fr", "de", "es").forEach { code ->
                if (code !in this && !code.equals(targetLang, ignoreCase = true)) {
                    add(code)
                }
            }
        }

        var origContent: String? = null
        var origLang: String? = null
        for (lang in candidateLangs) {
            val p = joinNasPath(parent, "$stem.$lang.srt")
            val text = client.readSmallTextFile(p)
            if (!text.isNullOrBlank()) {
                origContent = text
                origLang = lang
                break
            }
        }

        Triple(trContent, origContent, origLang)
    }

    fun discardCachedSubtitles() {
        cacheDiscarded = true
        runCatching { SubtitleCacheStore.delete(context, target.key) }
    }

    fun flushCacheNow() {
        val handle = nativeHandle.get()
        if (handle == 0L || usingSidecar || cacheDiscarded) return
        scope.launch {
            saveCacheNow(handle)
        }
    }

    fun exportCurrentSrt(): SrtExportResponse? {
        val handle = nativeHandle.get()
        if (handle == 0L) return null
        val raw = runCatching { SnapSubNative.nativeExportSrtJson(handle) }.getOrNull() ?: return null
        return runCatching { json.decodeFromString<SrtExportResponse>(raw) }
            .getOrNull()
            ?.takeIf { it.ok }
    }

    private fun startStreamStatsPoller(proxy: LocalRangeProxyServer) {
        streamStatsJob?.cancel()
        streamStatsJob = scope.launch {
            while (isActive && proxyServer === proxy) {
                val stats = proxy.streamCacheStats()
                _state.value = _state.value.copy(streamStats = stats)
                delay(500L)
            }
        }
    }

    private fun startAutoCacheSaver(handle: Long) {
        autoSaveJob?.cancel()
        autoSaveJob = scope.launch {
            while (isActive && nativeHandle.get() == handle) {
                delay(10_000L)
                saveCacheNow(handle)
            }
        }
    }

    private fun saveCacheNow(handle: Long) {
        if (handle == 0L || usingSidecar || cacheDiscarded) return
        val export = runCatching {
            val raw = SnapSubNative.nativeExportSrtJson(handle)
            json.decodeFromString<SrtExportResponse>(raw)
        }.getOrNull() ?: return
        if (!export.ok || export.totalCues <= 0) return
        val sig = export.totalCues to export.translatedCues
        if (sig == lastSavedSignature) return
        runCatching {
            SubtitleCacheStore.save(context, target.key, target.title, export)
            lastSavedSignature = sig
        }
    }

    override fun close() {
        lookaheadJob?.cancel()
        seekDebounceJob?.cancel()
        overlayPollJob?.cancel()
        autoSaveJob?.cancel()
        streamStatsJob?.cancel()
        val handle = nativeHandle.getAndSet(0L)
        if (handle != 0L) {
            saveCacheNow(handle)
            runCatching { SnapSubNative.nativeDestroySession(handle) }
        }
        scope.cancel()
        runCatching { proxyServer?.close() }
        proxyServer = null
        runCatching { nasClient?.close() }
        nasClient = null
    }

    private fun normalizeLangAlias(raw: String): String = when (raw.trim().lowercase()) {
        "ko", "kr", "kor", "korean" -> "ko"
        "ja", "jp", "jpn", "japanese" -> "ja"
        "zh", "cmn", "zho", "zh-cn", "zh-tw", "zh-hans", "zh-hant", "chinese" -> "zh"
        "en", "eng", "english" -> "en"
        else -> raw.trim().lowercase()
    }

    private fun isSameLanguage(src: String, dst: String): Boolean {
        val normDst = normalizeLangAlias(dst).ifEmpty { "ko" }
        val normSrc = normalizeLangAlias(src)
        return normSrc.isNotEmpty() && normSrc == normDst
    }
}
