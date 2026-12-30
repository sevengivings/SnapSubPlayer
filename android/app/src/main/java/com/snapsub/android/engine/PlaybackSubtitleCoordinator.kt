package com.snapsub.android.engine

import android.content.Context
import com.snapsub.android.audio.AndroidAudioExtractor
import com.snapsub.android.data.NasServer
import com.snapsub.android.data.PlayerSettings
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
import com.snapsub.android.nativebridge.WindowProcessResponse
import com.snapsub.android.proxy.LocalRangeProxyServer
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
import java.util.concurrent.atomic.AtomicLong

data class SubtitleUiState(
    val ready: Boolean = false,
    val proxyUrl: String? = null,
    val statusText: String = "연결 준비 중...",
    val detectedLang: String? = null,
    val errorText: String? = null,
    val bufferAheadS: Double = 0.0,
    val activeSubtitle: ActiveSubtitleDto = ActiveSubtitleDto(),
    val bilingual: Boolean = false,
    val fontSizeSp: Int = 20,
    val style: String = "polite",
    val hasTranslator: Boolean = false,
    val usingSidecarSrt: Boolean = false,
)

class PlaybackSubtitleCoordinator(
    private val context: Context,
    private val server: NasServer,
    private val mediaPath: String,
    initialSettings: PlayerSettings,
) : Closeable {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }
    private val modelManager = ModelManager(context)

    private var nasClient: NasClient? = null
    private var proxyServer: LocalRangeProxyServer? = null
    private val nativeHandle = AtomicLong(0L)
    private var currentGen = 1L
    private var currentSettings = initialSettings
    private var hasAsr = false

    @Volatile
    private var currentPositionS: Double = 0.0

    private var lookaheadJob: Job? = null
    private var seekDebounceJob: Job? = null
    private var overlayPollJob: Job? = null

    private val _state = MutableStateFlow(
        SubtitleUiState(
            bilingual = initialSettings.bilingual,
            fontSizeSp = initialSettings.fontSizeSp,
            style = initialSettings.style,
            hasTranslator = initialSettings.translateEnabled && initialSettings.apiUrl.isNotBlank(),
        )
    )
    val state: StateFlow<SubtitleUiState> = _state.asStateFlow()

    fun start() {
        scope.launch {
            try {
                _state.value = _state.value.copy(statusText = "NAS 연결 중...")
                val client = createNasClient(server)
                nasClient = client

                val fileSize = client.openRandomAccess(mediaPath).use { it.sizeBytes }
                val proxy = LocalRangeProxyServer(client, mediaPath, fileSize)
                proxyServer = proxy

                val (trSrt, origSrt, origLangHint) = if (currentSettings.useExistingSrt) {
                    discoverSidecarSrts(client, mediaPath, currentSettings.lang, currentSettings.targetLang)
                } else {
                    Triple(null, null, null)
                }

                // Publish proxy URL immediately so video can buffer & start playing
                _state.value = _state.value.copy(
                    ready = true,
                    proxyUrl = proxy.url,
                    statusText = when {
                        trSrt != null -> "기존 자막 로드 중..."
                        origSrt != null -> "원문 자막 로드 중..."
                        else -> "음성 모델 준비 중..."
                    },
                )

                val useTranslator = currentSettings.translateEnabled && currentSettings.apiUrl.isNotBlank()
                val vadFile = if (trSrt == null && origSrt == null) {
                    modelManager.ensureVad { label, _ ->
                        _state.value = _state.value.copy(statusText = label)
                    }
                } else null

                val sourceLang = when {
                    origLangHint != null -> origLangHint
                    trSrt != null -> currentSettings.lang.takeIf { !it.equals("auto", ignoreCase = true) } ?: "ja"
                    currentSettings.lang.equals("auto", ignoreCase = true) -> {
                        val lidFile = modelManager.ensureTinylid { label, _ ->
                            _state.value = _state.value.copy(statusText = label)
                        }
                        _state.value = _state.value.copy(statusText = "언어 자동 감지 중...")
                        val sample = runCatching {
                            AndroidAudioExtractor.extractSamplePcm(proxy.url, 0.0, 12.0)
                        }.getOrDefault(FloatArray(0))
                        if (sample.size >= AndroidAudioExtractor.TARGET_SAMPLE_RATE) {
                            val rawDetect = SnapSubNative.nativeDetectLanguage(
                                lidFile.absolutePath,
                                vadFile!!.absolutePath,
                                sample
                            )
                            val parsed = runCatching {
                                json.decodeFromString<DetectLangResponse>(rawDetect)
                            }.getOrNull()
                            parsed?.lang ?: "ja"
                        } else {
                            "ja"
                        }
                    }
                    else -> currentSettings.lang
                }

                val tzfFile = if (trSrt == null && origSrt == null) {
                    val (_, tzf) = modelManager.ensureLanguagePack(sourceLang) { label, _ ->
                        _state.value = _state.value.copy(statusText = label)
                    }
                    tzf
                } else null

                hasAsr = tzfFile != null && vadFile != null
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
                )

                val handle = SnapSubNative.nativeCreateSession(json.encodeToString(initPayload))
                if (handle == 0L) {
                    val err = SnapSubNative.nativeLastError().ifBlank { "네이티브 세션 생성 실패" }
                    _state.value = _state.value.copy(errorText = err, statusText = "오류")
                    return@launch
                }
                nativeHandle.set(handle)

                val usingSidecar = trSrt != null || origSrt != null
                if (usingSidecar) {
                    val count = SnapSubNative.nativeLoadSrtContent(
                        handle,
                        trSrt.orEmpty(),
                        origSrt.orEmpty()
                    )
                    _state.value = _state.value.copy(
                        detectedLang = sourceLang,
                        usingSidecarSrt = true,
                        hasTranslator = (useTranslator && trSrt == null) || (trSrt != null && origSrt != null),
                        statusText = when {
                            trSrt != null -> "자막 로드됨 (${count}줄)"
                            else -> "원문 자막 (${count}줄) · 번역 대기"
                        },
                    )
                } else {
                    _state.value = _state.value.copy(
                        detectedLang = sourceLang,
                        usingSidecarSrt = false,
                        hasTranslator = useTranslator,
                        statusText = "자막 생성 중 ($sourceLang)",
                    )
                }

                startOverlayPoller(handle)
                if (hasAsr) {
                    restartLookaheadFrom(0.0)
                } else if (origSrt != null && trSrt == null && useTranslator) {
                    restartSidecarTranslationFrom(0.0)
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
                    restartLookaheadFrom(preRoll)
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
                if (dto != _state.value.activeSubtitle || kotlin.math.abs(ahead - _state.value.bufferAheadS) >= 0.5) {
                    _state.value = _state.value.copy(
                        activeSubtitle = dto,
                        bufferAheadS = ahead,
                    )
                }
                delay(50L)
            }
        }
    }

    private fun restartLookaheadFrom(startS: Double) {
        val handle = nativeHandle.get()
        val url = proxyServer?.url ?: return
        if (handle == 0L) return

        lookaheadJob?.cancel()
        currentGen = SnapSubNative.nativeBumpGeneration(handle)
        val myGen = currentGen
        val lookaheadS = currentSettings.lookaheadS.coerceAtLeast(20.0)

        lookaheadJob = scope.launch {
            _state.value = _state.value.copy(
                statusText = "자막 생성 중 (${_state.value.detectedLang ?: ""})",
                errorText = null,
            )
            runCatching {
                AndroidAudioExtractor.decodeWindows(
                    url = url,
                    startS = startS,
                    windowS = 4.0,
                    stepS = 2.0,
                ) { pcm, offsetS, windowEndS ->
                    while (isActive && nativeHandle.get() == handle && offsetS > currentPositionS + lookaheadS) {
                        delay(250L)
                    }
                    if (!isActive || nativeHandle.get() != handle) return@decodeWindows false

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
                        _state.value = _state.value.copy(errorText = "번역/인식 경고: ${res.error}")
                    }
                    true
                }
            }.onFailure { err ->
                if (isActive) {
                    _state.value = _state.value.copy(errorText = "오디오 추출 오류: ${err.message}")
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

    override fun close() {
        lookaheadJob?.cancel()
        seekDebounceJob?.cancel()
        overlayPollJob?.cancel()
        scope.cancel()
        val handle = nativeHandle.getAndSet(0L)
        if (handle != 0L) {
            runCatching { SnapSubNative.nativeDestroySession(handle) }
        }
        runCatching { proxyServer?.close() }
        proxyServer = null
        runCatching { nasClient?.close() }
        nasClient = null
    }
}
