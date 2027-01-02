package com.snapsub.android.vr

import android.content.Intent
import android.graphics.SurfaceTexture
import android.os.Bundle
import android.view.Surface
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.VideoSize
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import com.snapsub.android.MainActivity
import com.snapsub.android.data.AppPreferences
import com.snapsub.android.data.PlaybackTarget
import com.snapsub.android.data.PlayerSettings
import com.snapsub.android.data.nextKoreanStyle
import com.snapsub.android.engine.PlaybackSubtitleCoordinator
import com.snapsub.android.proxy.StreamCacheStats
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

class VrPlayerActivity : ComponentActivity() {
    private lateinit var prefs: AppPreferences
    private lateinit var target: PlaybackTarget
    private lateinit var settings: PlayerSettings
    private lateinit var coordinator: PlaybackSubtitleCoordinator
    private lateinit var exoPlayer: ExoPlayer
    private lateinit var subtitleRenderer: VrSubtitleRenderer
    private lateinit var oscRenderer: VrOscRenderer
    private lateinit var toastRenderer: VrToastRenderer

    private val uiScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private var vrHandle: Long = 0L
    private var initialResumePositionMs: Long = 0L
    private var lastLoadedUrl: String? = null
    private var initialPlaybackStarted: Boolean = false
    private var bypassInitialWait: Boolean = false
    private var warmupTimerStarted: Boolean = false

    private var projectionType: Int = VrNativeBridge.PROJ_180
    private var stereoMode: Int = VrNativeBridge.STEREO_SBS_LR
    private var subDistanceM: Float = 3.5f
    private var subPitchDeg: Float = -18.0f
    private var headFollow: Boolean = false
    private var qualityFilter: Int = VrNativeBridge.FILTER_AUTO
    private var subEyeMode: Int = VrNativeBridge.SUB_EYE_BOTH

    private var oscVisible: Boolean = true
    private var oscOpenedManually: Boolean = false
    private var oscAutoHideAtMs: Long = 0L
    private var toastTitle: String = ""
    private var toastHelp: String = ""
    private var toastVisible: Boolean = false
    private var toastHideAtMs: Long = 0L
    private var showingBufferToast: Boolean = false
    private var bufferingSinceMs: Long = 0L
    private var cursorHit: Boolean = false
    private var cursorU: Float = -1f
    private var cursorV: Float = -1f
    private var isDraggingSeek: Boolean = false
    private var seekPreviewFraction: Float? = null

    private val surfaceLock = Any()
    private var surfaceTexture: SurfaceTexture? = null
    private var glesVideoSurface: Surface? = null
    private var directVideoSurface: Surface? = null
    private var activeSurfaceIsDirect: Boolean? = null
    @Volatile
    private var frameAvailable: Boolean = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)

        val launch = VrPlaybackLaunchStore.current
        if (launch == null) {
            finish()
            return
        }

        prefs = AppPreferences(applicationContext)
        target = launch.target
        // Cap TinyASR to 2 threads on Quest 2 so 72Hz VR rendering stays smooth.
        settings = launch.settings.copy(asrThreads = minOf(launch.settings.asrThreads, 2))
        initialResumePositionMs = launch.initialResumePositionMs
        val detected = VrFormatDetector.detect(target.title)
        projectionType = launch.initialProjectionType ?: detected.projectionType
        stereoMode = launch.initialStereoMode ?: detected.stereoMode
        subDistanceM = settings.vrSubDistanceM.coerceIn(1.5f, 8.0f)
        subPitchDeg = settings.vrSubPitchDeg.coerceIn(-35f, 10f)
        headFollow = settings.vrHeadFollow
        qualityFilter = settings.vrQualityFilter.coerceIn(0, VrNativeBridge.FILTER_COUNT - 1)
        subEyeMode = settings.vrSubEyeMode.coerceIn(0, VrNativeBridge.SUB_EYE_COUNT - 1)

        subtitleRenderer = VrSubtitleRenderer()
        oscRenderer = VrOscRenderer()
        toastRenderer = VrToastRenderer()

        val exoBuilder = ExoPlayer.Builder(this)
        if (target is PlaybackTarget.Nas) {
            @Suppress("OPT_IN_USAGE")
            val httpFactory = DefaultHttpDataSource.Factory()
                .setConnectTimeoutMs(15_000)
                .setReadTimeoutMs(45_000)
                .setAllowCrossProtocolRedirects(true)
            @Suppress("OPT_IN_USAGE")
            val dataSourceFactory = DefaultDataSource.Factory(this, httpFactory)
            @Suppress("OPT_IN_USAGE")
            val mediaSourceFactory = DefaultMediaSourceFactory(dataSourceFactory)
            @Suppress("OPT_IN_USAGE")
            val loadControl = DefaultLoadControl.Builder()
                .setBufferDurationsMs(30_000, 120_000, 4_000, 10_000)
                .setTargetBufferBytes(128 * 1024 * 1024)
                .setPrioritizeTimeOverSizeThresholds(false)
                .build()
            exoBuilder.setMediaSourceFactory(mediaSourceFactory)
            exoBuilder.setLoadControl(loadControl)
        }
        exoPlayer = exoBuilder.build().apply {
            playWhenReady = false
            addListener(object : Player.Listener {
                override fun onPlaybackStateChanged(playbackState: Int) {
                    val label = when (playbackState) {
                        Player.STATE_IDLE -> "IDLE"
                        Player.STATE_BUFFERING -> "BUFFERING"
                        Player.STATE_READY -> "READY"
                        Player.STATE_ENDED -> "ENDED"
                        else -> "STATE_$playbackState"
                    }
                    android.util.Log.i(
                        "SnapSubVR",
                        "ExoPlayer state=$label pos=${currentPosition}ms buf=${bufferedPosition - currentPosition}ms playWhenReady=$playWhenReady"
                    )
                    if (playbackState == Player.STATE_BUFFERING && bufferingSinceMs == 0L) {
                        bufferingSinceMs = System.currentTimeMillis()
                    } else if (playbackState != Player.STATE_BUFFERING) {
                        bufferingSinceMs = 0L
                        if (showingBufferToast) {
                            showingBufferToast = false
                            toastVisible = false
                            pushToastUpdate()
                        }
                    }
                }

                override fun onPlayerError(error: PlaybackException) {
                    android.util.Log.w(
                        "SnapSubVR",
                        "ExoPlayer error code=${error.errorCodeName} msg=${error.message}",
                        error
                    )
                }

                override fun onPositionDiscontinuity(
                    oldPosition: Player.PositionInfo,
                    newPosition: Player.PositionInfo,
                    reason: Int,
                ) {
                    if (reason == Player.DISCONTINUITY_REASON_SEEK ||
                        reason == Player.DISCONTINUITY_REASON_SEEK_ADJUSTMENT
                    ) {
                        coordinator.onSeek(newPosition.positionMs / 1000.0)
                    }
                }

                override fun onIsPlayingChanged(isPlaying: Boolean) {
                    pushOscUpdate()
                }

                override fun onRenderedFirstFrame() {
                    val vs = videoSize
                    if (vs.width > 0 && vs.height > 0) {
                        android.util.Log.i(
                            "SnapSubVR",
                            "Decoder first frame: ${vs.width}x${vs.height} direct=${activeSurfaceIsDirect == true}"
                        )
                    }
                    if (activeSurfaceIsDirect == true && vrHandle != 0L) {
                        VrNativeBridge.nativeSetDirectVideoReady(vrHandle, true, vs.width, vs.height)
                    }
                    pushOscUpdate()
                }

                override fun onVideoSizeChanged(videoSize: VideoSize) {
                    if (videoSize.width > 0 && videoSize.height > 0) {
                        android.util.Log.i(
                            "SnapSubVR",
                            "Decoder videoSizeChanged: ${videoSize.width}x${videoSize.height} par=${videoSize.pixelWidthHeightRatio} direct=${activeSurfaceIsDirect == true}"
                        )
                    }
                    if (activeSurfaceIsDirect == true && vrHandle != 0L && videoSize.width > 0 && videoSize.height > 0) {
                        VrNativeBridge.nativeSetDirectVideoReady(vrHandle, true, videoSize.width, videoSize.height)
                    }
                }
            })
        }

        coordinator = PlaybackSubtitleCoordinator(
            context = applicationContext,
            target = target,
            initialSettings = settings,
            initialResumePositionMs = initialResumePositionMs,
        )
        coordinator.start()

        vrHandle = VrNativeBridge.nativeStart(this)
        if (vrHandle == 0L) {
            finish()
            return
        }
        pushDisplayConfig()
        VrNativeBridge.nativeSetQualityFilter(vrHandle, qualityFilter)
        VrNativeBridge.nativeSetSubEyeMode(vrHandle, subEyeMode)
        VrNativeBridge.nativeSetOscVisible(vrHandle, oscVisible)
        pushSubtitleUpdate()
        pushOscUpdate()

        startUiLoop()
    }

    private fun startUiLoop() {
        uiScope.launch {
            coordinator.state.collect { uiState ->
                val url = uiState.proxyUrl
                if (url != null && url != lastLoadedUrl) {
                    lastLoadedUrl = url
                    exoPlayer.setMediaItem(MediaItem.fromUri(url))
                    if (initialResumePositionMs >= 5_000L) {
                        exoPlayer.seekTo(initialResumePositionMs)
                    }
                    exoPlayer.prepare()
                    exoPlayer.playWhenReady = initialPlaybackStarted
                }

                if (uiState.sessionReady && !initialPlaybackStarted && !warmupTimerStarted) {
                    warmupTimerStarted = true
                    val waitMs = if (uiState.hasTranslator) 15_000L else 6_000L
                    uiScope.launch {
                        delay(waitMs)
                        bypassInitialWait = true
                    }
                }

                if (uiState.proxyUrl != null && uiState.errorText != null && !initialPlaybackStarted) {
                    bypassInitialWait = true
                }
            }
        }

        uiScope.launch {
            var tick = 0
            while (true) {
                val uiState = coordinator.state.value
                val translationWarmupReady = !uiState.hasTranslator ||
                    (uiState.bufferAheadS >= 12.0 && uiState.totalCues == 0) ||
                    (uiState.bufferAheadS >= 4.0 && uiState.pendingTranslations == 0 && uiState.translatedCues > 0) ||
                    (uiState.bufferAheadS >= 4.0 && uiState.translatedCues > uiState.restoredTranslatedCues)

                val readyToAutoPlay = bypassInitialWait ||
                    (uiState.sessionReady && (
                        (uiState.usingSidecarSrt && !uiState.hasTranslator) ||
                            (!uiState.hasAsr && (!uiState.hasTranslator || uiState.translatedCues > 0 || uiState.pendingTranslations == 0)) ||
                            (uiState.hasAsr && (uiState.bufferAheadS >= 4.0 || uiState.totalCues > 0) && translationWarmupReady)
                        ))

                if (uiState.proxyUrl != null && readyToAutoPlay && !initialPlaybackStarted) {
                    initialPlaybackStarted = true
                    exoPlayer.playWhenReady = true
                    if (!oscOpenedManually && uiState.errorText == null) {
                        setOscVisible(false, manual = false)
                    }
                }

                val nowMs = System.currentTimeMillis()
                if (oscVisible && !oscOpenedManually && oscAutoHideAtMs > 0L &&
                    uiState.errorText == null && nowMs >= oscAutoHideAtMs
                ) {
                    setOscVisible(false, manual = false)
                }

                if (target is PlaybackTarget.Nas && initialPlaybackStarted &&
                    exoPlayer.playWhenReady && exoPlayer.playbackState == Player.STATE_BUFFERING
                ) {
                    if (bufferingSinceMs == 0L) {
                        bufferingSinceMs = nowMs
                    }
                    if (nowMs - bufferingSinceMs >= 1_000L && (!toastVisible || showingBufferToast)) {
                        val stats = uiState.streamStats
                        val mbps = (stats?.downloadBytesPerSec ?: 0L) / (1024.0 * 1024.0)
                        val aheadMb = (stats?.cachedAheadBytes ?: 0L) / (1024L * 1024L)
                        val targetMb = (stats?.prefetchTargetBytes ?: 0L) / (1024L * 1024L)
                        showingBufferToast = true
                        toastTitle = "⏳ 원격 NAS 버퍼링 중..."
                        toastHelp = if (targetMb > 0L) {
                            String.format("다운로드 %.1f MB/s · 선행 캐시 %d MB (일시정지 시 최대 %d MB 적재)", mbps, aheadMb, targetMb)
                        } else {
                            String.format("다운로드 %.1f MB/s · 선행 캐시 %d MB", mbps, aheadMb)
                        }
                        toastVisible = true
                        toastHideAtMs = nowMs + 2_000L
                        pushToastUpdate()
                    }
                } else if (showingBufferToast) {
                    showingBufferToast = false
                    toastVisible = false
                    pushToastUpdate()
                }

                if (toastVisible && !showingBufferToast && nowMs >= toastHideAtMs) {
                    toastVisible = false
                    pushToastUpdate()
                }

                coordinator.updatePlaybackPosition(exoPlayer.currentPosition / 1000.0)
                pushSubtitleUpdate()
                if (oscVisible) {
                    pushOscUpdate()
                }

                tick++
                if (initialPlaybackStarted && tick % 30 == 0) {
                    savePosition()
                }
                delay(100L)
            }
        }
    }

    private fun setOscVisible(visible: Boolean, manual: Boolean) {
        oscVisible = visible
        oscOpenedManually = visible && manual
        oscAutoHideAtMs = 0L
        if (!visible) {
            cursorHit = false
            isDraggingSeek = false
            seekPreviewFraction = null
        }
        val h = vrHandle
        if (h != 0L) {
            VrNativeBridge.nativeSetOscVisible(h, visible)
        }
        if (visible) {
            pushOscUpdate()
        }
    }

    private fun persistVrSettings() {
        settings = settings.copy(
            vrSubDistanceM = subDistanceM,
            vrSubPitchDeg = subPitchDeg,
            vrHeadFollow = headFollow,
            vrQualityFilter = qualityFilter,
            vrSubEyeMode = subEyeMode,
        )
        prefs.saveSettings(settings)
    }

    private fun pushDisplayConfig() {
        val h = vrHandle
        if (h != 0L) {
            VrNativeBridge.nativeSetDisplayConfig(
                h,
                projectionType,
                stereoMode,
                subDistanceM,
                subPitchDeg,
                headFollow,
            )
        }
    }

    private fun pushSubtitleUpdate() {
        val h = vrHandle
        if (h == 0L) return
        val uiState = coordinator.state.value
        val changed = subtitleRenderer.renderIfChanged(
            VrSubtitleState(
                original = uiState.activeSubtitle.original,
                translated = uiState.activeSubtitle.translated.orEmpty(),
                visible = uiState.activeSubtitle.visible,
                bilingual = uiState.bilingual,
                hasTranslator = uiState.hasTranslator,
                fontSizeSp = uiState.fontSizeSp,
            )
        )
        if (changed) {
            VrNativeBridge.nativeUpdateSubBitmap(
                h,
                subtitleRenderer.pixelBuffer,
                VrSubtitleRenderer.WIDTH,
                VrSubtitleRenderer.HEIGHT,
                uiState.activeSubtitle.visible,
            )
        }
    }

    private fun formatStreamInfo(stats: StreamCacheStats?): String? {
        if (stats == null) return null
        val mbps = stats.downloadBytesPerSec / (1024.0 * 1024.0)
        val aheadMb = stats.cachedAheadBytes / (1024L * 1024L)
        return String.format("%.1f MB/s · 캐시 %dMB", mbps, aheadMb)
    }

    private fun showHandToast(title: String, help: String, durationMs: Long) {
        showingBufferToast = false
        toastTitle = title
        toastHelp = help
        toastVisible = true
        toastHideAtMs = System.currentTimeMillis() + durationMs
        pushToastUpdate()
    }

    private fun pushToastUpdate() {
        val h = vrHandle
        if (h == 0L || !::toastRenderer.isInitialized) return
        val changed = toastRenderer.renderIfChanged(toastTitle, toastHelp, toastVisible)
        if (changed || !toastVisible) {
            VrNativeBridge.nativeUpdateToastBitmap(
                h,
                toastRenderer.pixelBuffer,
                VrToastRenderer.WIDTH,
                VrToastRenderer.HEIGHT,
                toastVisible,
            )
        }
    }

    private fun pushOscUpdate() {
        val h = vrHandle
        if (h == 0L) return
        val uiState = coordinator.state.value
        val changed = oscRenderer.renderIfChanged(
            VrOscState(
                title = target.title,
                statusText = uiState.statusText,
                bufferAheadS = uiState.bufferAheadS,
                errorText = uiState.errorText,
                isPlaying = exoPlayer.isPlaying,
                positionMs = exoPlayer.currentPosition.coerceAtLeast(0L),
                durationMs = exoPlayer.duration.takeIf { it > 0L } ?: 0L,
                projectionType = projectionType,
                stereoMode = stereoMode,
                subDistanceM = subDistanceM,
                subPitchDeg = subPitchDeg,
                fontSizeSp = uiState.fontSizeSp,
                headFollow = headFollow,
                hasTranslator = uiState.hasTranslator,
                bilingual = uiState.bilingual,
                style = uiState.style,
                cursorHit = cursorHit,
                cursorU = cursorU,
                cursorV = cursorV,
                isDraggingSeek = isDraggingSeek,
                seekPreviewFraction = seekPreviewFraction,
                directHqActive = shouldUseDirectSurface(projectionType),
                qualityFilter = qualityFilter,
                subEyeMode = subEyeMode,
                streamInfoText = if (target is PlaybackTarget.Nas) formatStreamInfo(uiState.streamStats) else null,
            )
        )
        if (changed) {
            VrNativeBridge.nativeUpdateOscBitmap(
                h,
                oscRenderer.pixelBuffer,
                VrOscRenderer.WIDTH,
                VrOscRenderer.HEIGHT,
            )
        }
    }

    private fun savePosition() {
        if (!initialPlaybackStarted) return
        val dur = exoPlayer.duration.takeIf { it > 0L } ?: 0L
        prefs.savePlaybackPosition(target, exoPlayer.currentPosition.coerceAtLeast(0L), dur)
    }

    private fun exitToLibrary() {
        val intent = Intent(this, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        }
        startActivity(intent)
        finish()
    }

    private fun seekBySeconds(deltaS: Float) {
        val dur = exoPlayer.duration.takeIf { it > 0L } ?: Long.MAX_VALUE
        val nextMs = (exoPlayer.currentPosition + (deltaS * 1000f).toLong()).coerceIn(0L, dur)
        exoPlayer.seekTo(nextMs)
        coordinator.onSeek(nextMs / 1000.0)
        pushOscUpdate()
    }

    private fun shouldUseDirectSurface(projType: Int): Boolean =
        directVideoSurface != null && (
            projType == VrNativeBridge.PROJ_180 ||
                projType == VrNativeBridge.PROJ_360 ||
                projType == VrNativeBridge.PROJ_FLAT
            )

    private fun syncVideoSurfaceTarget() {
        val wantDirect = shouldUseDirectSurface(projectionType)
        if (activeSurfaceIsDirect == wantDirect) return
        val targetSurface = if (wantDirect) directVideoSurface else glesVideoSurface
        if (targetSurface == null) return
        activeSurfaceIsDirect = wantDirect
        if (vrHandle != 0L) {
            val vs = exoPlayer.videoSize
            VrNativeBridge.nativeSetDirectVideoReady(
                vrHandle,
                wantDirect && vs.width > 0 && vs.height > 0,
                vs.width,
                vs.height,
            )
        }
        exoPlayer.setVideoSurface(targetSurface)
    }

    private fun handleOscButton(id: String) {
        when (id) {
            VrOscRenderer.BTN_EXIT -> exitToLibrary()
            VrOscRenderer.BTN_CLOSE -> setOscVisible(false, manual = false)
            VrOscRenderer.BTN_PLAY_PAUSE -> {
                if (!initialPlaybackStarted) {
                    bypassInitialWait = true
                } else if (exoPlayer.isPlaying) {
                    exoPlayer.pause()
                } else {
                    exoPlayer.play()
                }
            }
            VrOscRenderer.BTN_SEEK_M60 -> seekBySeconds(-60f)
            VrOscRenderer.BTN_SEEK_M10 -> seekBySeconds(-10f)
            VrOscRenderer.BTN_SEEK_P10 -> seekBySeconds(10f)
            VrOscRenderer.BTN_SEEK_P60 -> seekBySeconds(60f)
            VrOscRenderer.BTN_PROJ -> {
                projectionType = (projectionType + 1) % VrNativeBridge.PROJ_COUNT
                pushDisplayConfig()
                syncVideoSurfaceTarget()
            }
            VrOscRenderer.BTN_STEREO -> {
                stereoMode = (stereoMode + 1) % VrNativeBridge.STEREO_COUNT
                pushDisplayConfig()
            }
            VrOscRenderer.BTN_RECENTER -> {
                if (vrHandle != 0L) VrNativeBridge.nativeRecenter(vrHandle)
            }
            VrOscRenderer.BTN_DEPTH_M -> {
                subDistanceM = (subDistanceM - 0.5f).coerceIn(1.5f, 8.0f)
                pushDisplayConfig()
                persistVrSettings()
            }
            VrOscRenderer.BTN_DEPTH_P -> {
                subDistanceM = (subDistanceM + 0.5f).coerceIn(1.5f, 8.0f)
                pushDisplayConfig()
                persistVrSettings()
            }
            VrOscRenderer.BTN_ANGLE_DN -> {
                subPitchDeg = (subPitchDeg - 3f).coerceIn(-35f, 10f)
                pushDisplayConfig()
                persistVrSettings()
            }
            VrOscRenderer.BTN_ANGLE_UP -> {
                subPitchDeg = (subPitchDeg + 3f).coerceIn(-35f, 10f)
                pushDisplayConfig()
                persistVrSettings()
            }
            VrOscRenderer.BTN_FONT_M -> {
                coordinator.adjustFontSize(-2)
                settings = settings.copy(fontSizeSp = (settings.fontSizeSp - 2).coerceIn(14, 34))
                prefs.saveSettings(settings)
                pushSubtitleUpdate()
            }
            VrOscRenderer.BTN_FONT_P -> {
                coordinator.adjustFontSize(2)
                settings = settings.copy(fontSizeSp = (settings.fontSizeSp + 2).coerceIn(14, 34))
                prefs.saveSettings(settings)
                pushSubtitleUpdate()
            }
            VrOscRenderer.BTN_FOLLOW -> {
                headFollow = !headFollow
                pushDisplayConfig()
                persistVrSettings()
            }
            VrOscRenderer.BTN_QUALITY -> {
                qualityFilter = (qualityFilter + 1) % VrNativeBridge.FILTER_COUNT
                if (vrHandle != 0L) VrNativeBridge.nativeSetQualityFilter(vrHandle, qualityFilter)
                persistVrSettings()
            }
            VrOscRenderer.BTN_SUB_EYE -> {
                subEyeMode = (subEyeMode + 1) % VrNativeBridge.SUB_EYE_COUNT
                if (vrHandle != 0L) VrNativeBridge.nativeSetSubEyeMode(vrHandle, subEyeMode)
                persistVrSettings()
            }
            VrOscRenderer.BTN_BILINGUAL -> {
                coordinator.toggleBilingual()
                settings = settings.copy(bilingual = !settings.bilingual)
                prefs.saveSettings(settings)
                pushSubtitleUpdate()
            }
            VrOscRenderer.BTN_STYLE -> {
                val nextStyle = nextKoreanStyle(coordinator.state.value.style)
                coordinator.setStyle(nextStyle)
                settings = settings.copy(style = nextStyle)
                prefs.saveSettings(settings)
            }
        }
        pushOscUpdate()
    }

    // Called from OpenXR render thread
    @Suppress("unused")
    fun onVideoSurfacesReady(glesTexId: Int, directSurface: Surface?) {
        synchronized(surfaceLock) {
            val st = SurfaceTexture(glesTexId).apply {
                setOnFrameAvailableListener {
                    frameAvailable = true
                }
            }
            surfaceTexture = st
            glesVideoSurface = Surface(st)
            directVideoSurface = directSurface
            runOnUiThread {
                if (!isDestroyed) {
                    activeSurfaceIsDirect = null
                    syncVideoSurfaceTarget()
                    pushOscUpdate()
                }
            }
        }
    }

    // Called from OpenXR render thread
    @Suppress("unused")
    fun updateVideoFrame(texMatrix: FloatArray): Boolean {
        synchronized(surfaceLock) {
            val st = surfaceTexture ?: return false
            if (!frameAvailable) return false
            frameAvailable = false
            return runCatching {
                st.updateTexImage()
                st.getTransformMatrix(texMatrix)
                true
            }.getOrDefault(false)
        }
    }

    // Called from OpenXR render thread
    @Suppress("unused")
    fun onVrAction(actionCode: Int, value: Float) {
        runOnUiThread {
            if (isDestroyed || isFinishing) return@runOnUiThread
            when (actionCode) {
                VrNativeBridge.ACTION_PLAY_PAUSE -> handleOscButton(VrOscRenderer.BTN_PLAY_PAUSE)
                VrNativeBridge.ACTION_EXIT -> exitToLibrary()
                VrNativeBridge.ACTION_XR_QUIT -> finish()
                VrNativeBridge.ACTION_CYCLE_MODE -> handleOscButton(VrOscRenderer.BTN_PROJ)
                VrNativeBridge.ACTION_CYCLE_STEREO -> handleOscButton(VrOscRenderer.BTN_STEREO)
                VrNativeBridge.ACTION_RECENTER -> pushOscUpdate()
                VrNativeBridge.ACTION_SEEK -> seekBySeconds(value)
                VrNativeBridge.ACTION_SUB_ANGLE -> {
                    subPitchDeg = value.coerceIn(-35f, 10f)
                    if (oscVisible) pushOscUpdate()
                }
                VrNativeBridge.ACTION_SUB_DEPTH -> {
                    subDistanceM = value.coerceIn(1.5f, 8.0f)
                    if (oscVisible) pushOscUpdate()
                }
                VrNativeBridge.ACTION_TOGGLE_BILINGUAL -> handleOscButton(VrOscRenderer.BTN_BILINGUAL)
                VrNativeBridge.ACTION_OSC_OPENED -> {
                    if (!initialPlaybackStarted) {
                        bypassInitialWait = true
                    }
                    setOscVisible(true, manual = true)
                }
                VrNativeBridge.ACTION_HAND_HINT -> {
                    when (value.toInt()) {
                        1 -> showHandToast("⏩ +60초 탐색", "오른손 엄지+검지 잡고 좌/우 이동: -60초/+60초 탐색", 2200L)
                        -1 -> showHandToast("⏪ -60초 탐색", "오른손 엄지+검지 잡고 좌/우 이동: -60초/+60초 탐색", 2200L)
                        2 -> {
                            val label = if (exoPlayer.playWhenReady) "▶ 재생" else "⏸ 일시정지"
                            showHandToast(label, "오른손 엄지+중지 잡기: 재생/일시정지", 2200L)
                        }
                        3 -> showHandToast("✋ 화면 이동 중", "오른손 엄지+중지 잡고 이동: 화면 이동", 6000L)
                        4 -> showHandToast("✋ 화면 이동", "오른손 엄지+중지 잡고 이동: 화면 이동", 1200L)
                    }
                }
            }
        }
    }

    // Called from OpenXR render thread
    @Suppress("unused")
    fun onVrPointer(
        hit: Boolean,
        u: Float,
        v: Float,
        triggerDown: Boolean,
        triggerPressed: Boolean,
        triggerReleased: Boolean,
    ) {
        runOnUiThread {
            if (isDestroyed || isFinishing || !oscVisible) return@runOnUiThread

            cursorHit = hit
            cursorU = u
            cursorV = v

            if (isDraggingSeek) {
                if (hit) {
                    val f = ((u * VrOscRenderer.WIDTH - 152f) / (1128f - 152f)).coerceIn(0f, 1f)
                    seekPreviewFraction = f
                }
                if (triggerReleased || !triggerDown) {
                    val f = seekPreviewFraction
                    val dur = exoPlayer.duration
                    if (f != null && dur > 0L) {
                        val nextMs = (f * dur).toLong().coerceIn(0L, dur)
                        exoPlayer.seekTo(nextMs)
                        coordinator.onSeek(nextMs / 1000.0)
                    }
                    isDraggingSeek = false
                    seekPreviewFraction = null
                }
                pushOscUpdate()
                return@runOnUiThread
            }

            if (triggerPressed) {
                if (!hit) {
                    if (initialPlaybackStarted) {
                        setOscVisible(false, manual = false)
                    }
                    return@runOnUiThread
                }
                oscOpenedManually = true
                when (val h = oscRenderer.hitTest(u, v)) {
                    is OscHit.SeekBar -> {
                        isDraggingSeek = true
                        seekPreviewFraction = h.fraction
                    }
                    is OscHit.Button -> handleOscButton(h.id)
                    OscHit.None -> Unit
                }
            }
            pushOscUpdate()
        }
    }

    override fun onPause() {
        super.onPause()
        if (::exoPlayer.isInitialized && exoPlayer.isPlaying) {
            exoPlayer.pause()
        }
        if (::prefs.isInitialized && ::settings.isInitialized) {
            persistVrSettings()
        }
        savePosition()
        if (::coordinator.isInitialized) {
            coordinator.flushCacheNow()
        }
    }

    override fun onDestroy() {
        uiScope.cancel()
        savePosition()
        if (::coordinator.isInitialized) {
            coordinator.flushCacheNow()
        }

        // Detach ExoPlayer BEFORE stopping OpenXR so MediaCodec releases directVideoSurface cleanly.
        if (::exoPlayer.isInitialized) {
            exoPlayer.setVideoSurface(null)
            exoPlayer.release()
        }

        val handle = vrHandle
        vrHandle = 0L
        if (handle != 0L) {
            VrNativeBridge.nativeStop(handle)
        }

        synchronized(surfaceLock) {
            directVideoSurface = null // owned & destroyed by OpenXR swapchain
            glesVideoSurface?.release()
            glesVideoSurface = null
            surfaceTexture?.release()
            surfaceTexture = null
        }
        if (::coordinator.isInitialized) {
            coordinator.close()
        }
        if (::subtitleRenderer.isInitialized) {
            subtitleRenderer.release()
        }
        if (::oscRenderer.isInitialized) {
            oscRenderer.release()
        }
        if (::toastRenderer.isInitialized) {
            toastRenderer.release()
        }
        super.onDestroy()
    }
}
