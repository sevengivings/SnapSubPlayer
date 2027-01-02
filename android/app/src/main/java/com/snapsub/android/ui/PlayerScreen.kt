package com.snapsub.android.ui

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.widget.FrameLayout
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.OptIn
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.ui.PlayerView
import com.snapsub.android.data.PlaybackTarget
import com.snapsub.android.data.PlayerSettings
import com.snapsub.android.data.SubtitleCacheStore
import com.snapsub.android.data.nextKoreanStyle
import com.snapsub.android.data.styleLabelKo
import com.snapsub.android.engine.PlaybackSubtitleCoordinator
import com.snapsub.android.local.LocalVideoStore
import com.snapsub.android.nativebridge.SrtExportResponse
import com.snapsub.android.ui.theme.BgCard
import com.snapsub.android.ui.theme.ErrRed
import com.snapsub.android.ui.theme.OkGreen
import com.snapsub.android.ui.theme.TextMuted
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private tailrec fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findActivity()
    else -> null
}

@OptIn(UnstableApi::class)
@Composable
fun PlayerScreen(
    target: PlaybackTarget,
    settings: PlayerSettings,
    initialResumePositionMs: Long = 0L,
    onSavePlaybackPosition: (positionMs: Long, durationMs: Long) -> Unit = { _, _ -> },
    onSettingsChange: (PlayerSettings) -> Unit,
    isQuestDevice: Boolean = false,
    onSwitchToVr: ((positionMs: Long) -> Unit)? = null,
    onBack: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val activity = remember(context) { context.findActivity() }

    val coordinator = remember(target.key) {
        PlaybackSubtitleCoordinator(
            context = context.applicationContext,
            target = target,
            initialSettings = settings,
            initialResumePositionMs = initialResumePositionMs,
        )
    }
    val uiState by coordinator.state.collectAsState()

    val exoPlayer = remember(target.key) {
        val builder = ExoPlayer.Builder(context)
        if (target is PlaybackTarget.Nas) {
            val httpFactory = DefaultHttpDataSource.Factory()
                .setConnectTimeoutMs(15_000)
                .setReadTimeoutMs(45_000)
                .setAllowCrossProtocolRedirects(true)
            val dataSourceFactory = DefaultDataSource.Factory(context, httpFactory)
            val mediaSourceFactory = DefaultMediaSourceFactory(dataSourceFactory)
            val loadControl = DefaultLoadControl.Builder()
                .setBufferDurationsMs(30_000, 120_000, 4_000, 10_000)
                .setTargetBufferBytes(128 * 1024 * 1024)
                .setPrioritizeTimeOverSizeThresholds(false)
                .build()
            builder.setMediaSourceFactory(mediaSourceFactory)
            builder.setLoadControl(loadControl)
        }
        builder.build().apply {
            playWhenReady = false
        }
    }
    var isBuffering by remember(target.key) { mutableStateOf(false) }
    var controlsVisible by remember { mutableStateOf(true) }
    var controlInteractionTick by remember { mutableStateOf(0) }
    var playerViewRef by remember { mutableStateOf<PlayerView?>(null) }
    var lastLoadedUrl by remember { mutableStateOf<String?>(null) }
    var initialPlaybackStarted by remember(target.key) { mutableStateOf(false) }
    var bypassInitialWait by remember(target.key) { mutableStateOf(false) }
    var showResumeBanner by remember(target.key) { mutableStateOf(initialResumePositionMs >= 5_000L) }
    var showExportDialog by remember { mutableStateOf(false) }
    var exportSnapshot by remember { mutableStateOf<SrtExportResponse?>(null) }
    var exportFeedback by remember { mutableStateOf<String?>(null) }
    var exportIsError by remember { mutableStateOf(false) }

    val saveSrtPicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.CreateDocument("application/x-subrip")
    ) { uri ->
        val snap = exportSnapshot ?: return@rememberLauncherForActivityResult
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            val content = snap.translatedSrt.ifBlank { snap.originalSrt }
            val ok = withContext(Dispatchers.IO) {
                runCatching {
                    context.contentResolver.openOutputStream(uri)?.use { out ->
                        out.write(content.toByteArray(Charsets.UTF_8))
                        out.flush()
                    } ?: error("파일 쓰기 스트림을 열지 못했습니다.")
                }
            }
            ok.onSuccess {
                exportFeedback = "선택한 위치에 SRT 저장 완료 (${snap.totalCues}줄)"
                exportIsError = false
            }.onFailure { err ->
                exportFeedback = "저장 실패: ${err.message}"
                exportIsError = true
            }
        }
    }

    // Keep screen on & enable immersive fullscreen during playback
    DisposableEffect(activity) {
        val window = activity?.window
        window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        val insetsController = window?.let { WindowCompat.getInsetsController(it, it.decorView) }
        insetsController?.systemBarsBehavior =
            WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        insetsController?.hide(WindowInsetsCompat.Type.systemBars())
        onDispose {
            insetsController?.show(WindowInsetsCompat.Type.systemBars())
            window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
    }

    val lifecycleOwner = LocalLifecycleOwner.current
    val latestInitialStarted by rememberUpdatedState(initialPlaybackStarted)
    val latestSavePosition by rememberUpdatedState(onSavePlaybackPosition)
    DisposableEffect(lifecycleOwner, exoPlayer, coordinator) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_PAUSE) {
                if (exoPlayer.isPlaying) {
                    exoPlayer.pause()
                }
                if (latestInitialStarted) {
                    val dur = exoPlayer.duration.takeIf { it > 0L } ?: 0L
                    latestSavePosition(exoPlayer.currentPosition.coerceAtLeast(0L), dur)
                }
                coordinator.flushCacheNow()
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
        }
    }

    DisposableEffect(coordinator) {
        coordinator.start()
        val listener = object : Player.Listener {
            override fun onPlaybackStateChanged(playbackState: Int) {
                isBuffering = (playbackState == Player.STATE_BUFFERING)
            }

            override fun onPositionDiscontinuity(
                oldPosition: Player.PositionInfo,
                newPosition: Player.PositionInfo,
                reason: Int,
            ) {
                if (reason == Player.DISCONTINUITY_REASON_SEEK || reason == Player.DISCONTINUITY_REASON_SEEK_ADJUSTMENT) {
                    coordinator.onSeek(newPosition.positionMs / 1000.0)
                }
            }
        }
        exoPlayer.addListener(listener)
        onDispose {
            if (initialPlaybackStarted) {
                val dur = exoPlayer.duration.takeIf { it > 0L } ?: 0L
                onSavePlaybackPosition(exoPlayer.currentPosition.coerceAtLeast(0L), dur)
            }
            exoPlayer.removeListener(listener)
            exoPlayer.release()
            coordinator.close()
        }
    }

    LaunchedEffect(uiState.proxyUrl) {
        val url = uiState.proxyUrl ?: return@LaunchedEffect
        if (url != lastLoadedUrl) {
            lastLoadedUrl = url
            exoPlayer.setMediaItem(MediaItem.fromUri(url))
            if (initialResumePositionMs >= 5_000L) {
                exoPlayer.seekTo(initialResumePositionMs)
            }
            exoPlayer.prepare()
            exoPlayer.playWhenReady = initialPlaybackStarted
        }
    }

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

    LaunchedEffect(uiState.sessionReady, uiState.hasTranslator) {
        if (uiState.sessionReady && !initialPlaybackStarted) {
            delay(if (uiState.hasTranslator) 15_000L else 6_000L)
            bypassInitialWait = true
        }
    }

    LaunchedEffect(uiState.proxyUrl, uiState.errorText) {
        if (uiState.proxyUrl != null && uiState.errorText != null && !initialPlaybackStarted) {
            bypassInitialWait = true
        }
    }

    LaunchedEffect(readyToAutoPlay, uiState.proxyUrl) {
        if (uiState.proxyUrl != null && readyToAutoPlay && !initialPlaybackStarted) {
            initialPlaybackStarted = true
            exoPlayer.playWhenReady = true
        }
    }

    LaunchedEffect(exoPlayer) {
        var tick = 0
        while (true) {
            coordinator.updatePlaybackPosition(exoPlayer.currentPosition / 1000.0)
            tick++
            if (initialPlaybackStarted && tick % 60 == 0) {
                val dur = exoPlayer.duration.takeIf { it > 0L } ?: 0L
                onSavePlaybackPosition(exoPlayer.currentPosition.coerceAtLeast(0L), dur)
            }
            delay(50L)
        }
    }

    LaunchedEffect(initialPlaybackStarted) {
        if (initialPlaybackStarted && showResumeBanner) {
            delay(6500L)
            showResumeBanner = false
        }
    }

    LaunchedEffect(exportFeedback) {
        if (exportFeedback != null) {
            delay(4000L)
            exportFeedback = null
        }
    }

    LaunchedEffect(controlInteractionTick) {
        if (controlInteractionTick > 0) {
            playerViewRef?.showController()
        }
    }

    LaunchedEffect(showExportDialog) {
        if (showExportDialog) {
            playerViewRef?.controllerShowTimeoutMs = 0
            playerViewRef?.showController()
        } else {
            playerViewRef?.controllerShowTimeoutMs = 4500
        }
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color.Black)
    ) {
        if (uiState.proxyUrl != null) {
            AndroidView(
                modifier = Modifier.fillMaxSize(),
                factory = { ctx ->
                    PlayerView(ctx).apply {
                        layoutParams = FrameLayout.LayoutParams(
                            ViewGroup.LayoutParams.MATCH_PARENT,
                            ViewGroup.LayoutParams.MATCH_PARENT,
                        )
                        useController = true
                        controllerAutoShow = true
                        controllerShowTimeoutMs = 4500
                        setControllerVisibilityListener(
                            PlayerView.ControllerVisibilityListener { visibility ->
                                controlsVisible = (visibility == View.VISIBLE)
                            }
                        )
                        player = exoPlayer
                        playerViewRef = this
                    }
                },
                update = { view ->
                    playerViewRef = view
                    if (view.player !== exoPlayer) {
                        view.player = exoPlayer
                    }
                }
            )
        } else {
            Column(
                modifier = Modifier.align(Alignment.Center),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                CircularProgressIndicator(color = Color.White)
                Spacer(Modifier.padding(top = 12.dp))
                Text(uiState.statusText, color = Color.White)
                if (!uiState.errorText.isNullOrBlank()) {
                    Text(
                        uiState.errorText.orEmpty(),
                        color = ErrRed,
                        modifier = Modifier.padding(16.dp),
                        textAlign = TextAlign.Center,
                    )
                }
            }
        }

        // Preparation Progress Card (shown while models & initial subtitle buffer prepare)
        if (!initialPlaybackStarted && uiState.errorText == null) {
            Surface(
                color = Color.Black.copy(alpha = 0.78f),
                shape = RoundedCornerShape(14.dp),
                modifier = Modifier
                    .align(Alignment.Center)
                    .padding(horizontal = 28.dp)
                    .widthIn(min = 240.dp, max = 360.dp),
            ) {
                Column(
                    modifier = Modifier.padding(horizontal = 20.dp, vertical = 18.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    val waitingFirstTranslation = uiState.sessionReady &&
                        uiState.hasTranslator &&
                        uiState.totalCues > 0 &&
                        uiState.translatedCues <= uiState.restoredTranslatedCues
                    Text(
                        text = if (waitingFirstTranslation) "첫 번역 자막 준비 중..." else uiState.statusText,
                        color = Color.White,
                        style = MaterialTheme.typography.titleSmall,
                        textAlign = TextAlign.Center,
                    )
                    Spacer(Modifier.height(12.dp))
                    val prog = uiState.downloadProgress
                    if (prog != null) {
                        LinearProgressIndicator(
                            progress = { prog },
                            modifier = Modifier.fillMaxWidth(),
                            color = OkGreen,
                            trackColor = Color.White.copy(alpha = 0.2f),
                        )
                    } else {
                        LinearProgressIndicator(
                            modifier = Modifier.fillMaxWidth(),
                            color = OkGreen,
                            trackColor = Color.White.copy(alpha = 0.2f),
                        )
                    }
                    Spacer(Modifier.height(10.dp))
                    val hintText = when {
                        waitingFirstTranslation ->
                            "원문 ${uiState.totalCues}줄 인식됨 · 번역 응답 대기 중 (버퍼 +${uiState.bufferAheadS.toInt()}s)"
                        uiState.detectedLang != null && uiState.bufferAheadS > 0.1 ->
                            "언어: ${uiState.detectedLang} · 초기 버퍼 +${uiState.bufferAheadS.toInt()}s"
                        uiState.detectedLang != null ->
                            "감지된 언어: ${uiState.detectedLang} · 초기 자막을 준비 중입니다"
                        else ->
                            "모델 준비가 끝나면 자동으로 재생됩니다"
                    }
                    Text(
                        text = hintText,
                        color = Color(0xFFD0D5DA),
                        style = MaterialTheme.typography.bodySmall,
                        textAlign = TextAlign.Center,
                    )
                    Spacer(Modifier.height(6.dp))
                    TextButton(onClick = { bypassInitialWait = true }) {
                        Text("바로 재생", color = OkGreen)
                    }
                }
            }
        }

        // Live NAS Buffering Badge (shown when remote playback stalls waiting for data)
        if (target is PlaybackTarget.Nas && initialPlaybackStarted && isBuffering &&
            exoPlayer.playWhenReady && uiState.errorText == null
        ) {
            val stats = uiState.streamStats
            val mbps = (stats?.downloadBytesPerSec ?: 0L) / (1024.0 * 1024.0)
            val aheadMb = (stats?.cachedAheadBytes ?: 0L) / (1024L * 1024L)
            val targetMb = (stats?.prefetchTargetBytes ?: 0L) / (1024L * 1024L)
            Surface(
                color = Color.Black.copy(alpha = 0.78f),
                shape = RoundedCornerShape(14.dp),
                modifier = Modifier
                    .align(Alignment.Center)
                    .padding(horizontal = 24.dp),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 18.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(18.dp),
                        strokeWidth = 2.dp,
                        color = OkGreen,
                    )
                    Spacer(Modifier.width(12.dp))
                    Column {
                        Text(
                            text = "원격 NAS 버퍼링 중...",
                            color = Color.White,
                            style = MaterialTheme.typography.labelLarge,
                        )
                        Text(
                            text = if (targetMb > 0L) {
                                String.format("%.1f MB/s · 선행 캐시 %d MB (일시정지 시 최대 %d MB 적재)", mbps, aheadMb, targetMb)
                            } else {
                                String.format("%.1f MB/s · 선행 캐시 %d MB", mbps, aheadMb)
                            },
                            color = Color(0xFFD0D5DA),
                            style = MaterialTheme.typography.labelSmall,
                        )
                    }
                }
            }
        }

        // Persistent Compact Status Pill (visible even when controls auto-hide)
        val showStatusPill = initialPlaybackStarted && !controlsVisible && (
            uiState.errorText != null ||
                (uiState.hasTranslator && uiState.pendingTranslations > 0) ||
                (uiState.hasAsr && uiState.bufferAheadS < 3.0)
            )
        if (showStatusPill) {
            val isError = uiState.errorText != null
            val streamSuffix = uiState.streamStats?.let {
                String.format(" · %.1f MB/s · 캐시 %dMB", it.downloadBytesPerSec / (1024.0 * 1024.0), it.cachedAheadBytes / (1024L * 1024L))
            }.orEmpty()
            val pillText = when {
                isError -> uiState.errorText.orEmpty()
                uiState.hasTranslator && uiState.pendingTranslations > 0 ->
                    "번역 중 (${uiState.translatedCues}/${uiState.totalCues} · 대기 ${uiState.pendingTranslations}) · 버퍼 +${uiState.bufferAheadS.toInt()}s$streamSuffix"
                else ->
                    "음성 인식 중 (${uiState.detectedLang ?: ""}) · 버퍼 +${uiState.bufferAheadS.toInt()}s$streamSuffix"
            }
            Surface(
                color = Color.Black.copy(alpha = 0.68f),
                shape = RoundedCornerShape(18.dp),
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .statusBarsPadding()
                    .displayCutoutPadding()
                    .padding(top = 8.dp, start = 12.dp, end = 16.dp),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (!isError) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(14.dp),
                            strokeWidth = 2.dp,
                            color = OkGreen,
                        )
                        Spacer(Modifier.width(8.dp))
                    }
                    Text(
                        text = pillText,
                        color = if (isError) ErrRed else Color.White,
                        style = MaterialTheme.typography.labelSmall,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }

        // Resume Banner ("MM:SS부터 이어서 재생 · 처음부터")
        if (showResumeBanner && initialPlaybackStarted && initialResumePositionMs >= 5_000L) {
            Surface(
                color = Color.Black.copy(alpha = 0.78f),
                shape = RoundedCornerShape(18.dp),
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .statusBarsPadding()
                    .displayCutoutPadding()
                    .padding(top = if (controlsVisible) 58.dp else 8.dp, end = 12.dp),
            ) {
                Row(
                    modifier = Modifier.padding(start = 14.dp, end = 6.dp, top = 2.dp, bottom = 2.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "${LocalVideoStore.formatDuration(initialResumePositionMs)}부터 이어서 재생",
                        color = Color.White,
                        style = MaterialTheme.typography.labelSmall,
                    )
                    TextButton(
                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                        onClick = {
                            exoPlayer.seekTo(0L)
                            coordinator.onSeek(0.0)
                            val dur = exoPlayer.duration.takeIf { it > 0L } ?: 0L
                            onSavePlaybackPosition(0L, dur)
                            showResumeBanner = false
                        },
                    ) {
                        Text("처음부터", color = OkGreen, style = MaterialTheme.typography.labelSmall)
                    }
                }
            }
        }

        // Export Feedback Toast Pill
        val toastText = exportFeedback
        if (toastText != null) {
            Surface(
                color = Color.Black.copy(alpha = 0.82f),
                shape = RoundedCornerShape(16.dp),
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .padding(bottom = (uiState.subtitleBottomPaddingDp + 56).dp, start = 16.dp, end = 16.dp),
            ) {
                Text(
                    text = toastText,
                    color = if (exportIsError) ErrRed else OkGreen,
                    style = MaterialTheme.typography.labelMedium,
                    modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
                    textAlign = TextAlign.Center,
                )
            }
        }

        // Subtitle Overlay
        val sub = uiState.activeSubtitle
        if (sub.visible) {
            val origText = sub.original.trim()
            val trText = sub.translated?.trim().orEmpty()
            val hasDistinctPair = trText.isNotEmpty() && trText != origText
            Column(
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .padding(
                        start = 24.dp,
                        end = 24.dp,
                        bottom = uiState.subtitleBottomPaddingDp.dp,
                    ),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Surface(
                    color = Color.Black.copy(alpha = 0.62f),
                    shape = RoundedCornerShape(8.dp),
                ) {
                    Column(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        if (uiState.bilingual && hasDistinctPair) {
                            Text(
                                text = origText,
                                color = Color(0xFFD8DCE0),
                                fontSize = (uiState.fontSizeSp * 0.75f).sp,
                                textAlign = TextAlign.Center,
                            )
                            Text(
                                text = trText,
                                color = Color.White,
                                fontSize = uiState.fontSizeSp.sp,
                                fontWeight = FontWeight.Bold,
                                textAlign = TextAlign.Center,
                            )
                        } else if (trText.isNotEmpty()) {
                            Text(
                                text = trText,
                                color = Color.White,
                                fontSize = uiState.fontSizeSp.sp,
                                fontWeight = FontWeight.Bold,
                                textAlign = TextAlign.Center,
                            )
                        } else {
                            Text(
                                text = origText,
                                color = if (uiState.hasTranslator) Color(0xFFC8D8E8) else Color.White,
                                fontSize = uiState.fontSizeSp.sp,
                                fontWeight = FontWeight.Bold,
                                textAlign = TextAlign.Center,
                            )
                        }
                    }
                }
            }
        }

        // Minimal Top Overlay Bar
        if (controlsVisible || !initialPlaybackStarted || uiState.proxyUrl == null) {
            Surface(
                color = Color.Black.copy(alpha = 0.68f),
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .fillMaxWidth(),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .statusBarsPadding()
                        .displayCutoutPadding()
                        .padding(horizontal = 8.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Row(
                        modifier = Modifier.weight(1f),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        IconButton(onClick = onBack) {
                            Icon(
                                Icons.AutoMirrored.Filled.ArrowBack,
                                contentDescription = "나가기",
                                tint = Color.White,
                            )
                        }
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = target.title,
                                color = Color.White,
                                style = MaterialTheme.typography.titleSmall,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            val bufLabel = if (uiState.bufferAheadS > 0.5) {
                                " · 버퍼 +${uiState.bufferAheadS.toInt()}s"
                            } else ""
                            val streamLabel = if (target is PlaybackTarget.Nas) {
                                uiState.streamStats?.let {
                                    String.format(" · %.1f MB/s · 캐시 %dMB", it.downloadBytesPerSec / (1024.0 * 1024.0), it.cachedAheadBytes / (1024L * 1024L))
                                }.orEmpty()
                            } else ""
                            Text(
                                text = "${uiState.statusText}$bufLabel$streamLabel",
                                color = if (uiState.errorText != null) ErrRed else OkGreen,
                                style = MaterialTheme.typography.labelSmall,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        val compactPadding = PaddingValues(horizontal = 6.dp, vertical = 4.dp)
                        if (uiState.hasTranslator) {
                            TextButton(
                                contentPadding = compactPadding,
                                onClick = {
                                    coordinator.toggleBilingual()
                                    onSettingsChange(settings.copy(bilingual = !uiState.bilingual))
                                    controlInteractionTick++
                                }
                            ) {
                                Text(
                                    if (uiState.bilingual) "병기 ON" else "병기",
                                    color = if (uiState.bilingual) OkGreen else Color.White,
                                )
                            }
                            TextButton(
                                contentPadding = compactPadding,
                                onClick = {
                                    val nextStyle = nextKoreanStyle(uiState.style)
                                    coordinator.setStyle(nextStyle)
                                    onSettingsChange(settings.copy(style = nextStyle))
                                    controlInteractionTick++
                                }
                            ) {
                                Text(styleLabelKo(uiState.style), color = Color.White)
                            }
                        }
                        TextButton(
                            contentPadding = compactPadding,
                            onClick = {
                                coordinator.adjustFontSize(-2)
                                onSettingsChange(settings.copy(fontSizeSp = (uiState.fontSizeSp - 2).coerceIn(14, 34)))
                                controlInteractionTick++
                            }
                        ) {
                            Text("A-", color = Color.White)
                        }
                        TextButton(
                            contentPadding = compactPadding,
                            onClick = {
                                coordinator.adjustFontSize(2)
                                onSettingsChange(settings.copy(fontSizeSp = (uiState.fontSizeSp + 2).coerceIn(14, 34)))
                                controlInteractionTick++
                            }
                        ) {
                            Text("A+", color = Color.White)
                        }
                        IconButton(
                            modifier = Modifier.size(34.dp),
                            onClick = {
                                coordinator.adjustSubtitleBottomPadding(-8)
                                onSettingsChange(
                                    settings.copy(
                                        subtitleBottomPaddingDp = (uiState.subtitleBottomPaddingDp - 8).coerceIn(8, 180)
                                    )
                                )
                                controlInteractionTick++
                            }
                        ) {
                            Icon(
                                Icons.Filled.KeyboardArrowDown,
                                contentDescription = "자막 아래로",
                                tint = Color.White,
                            )
                        }
                        IconButton(
                            modifier = Modifier.size(34.dp),
                            onClick = {
                                coordinator.adjustSubtitleBottomPadding(8)
                                onSettingsChange(
                                    settings.copy(
                                        subtitleBottomPaddingDp = (uiState.subtitleBottomPaddingDp + 8).coerceIn(8, 180)
                                    )
                                )
                                controlInteractionTick++
                            }
                        ) {
                            Icon(
                                Icons.Filled.KeyboardArrowUp,
                                contentDescription = "자막 위로",
                                tint = Color.White,
                            )
                        }
                        if (isQuestDevice && onSwitchToVr != null) {
                            TextButton(
                                contentPadding = compactPadding,
                                onClick = {
                                    if (exoPlayer.isPlaying) {
                                        exoPlayer.pause()
                                    }
                                    val posMs = exoPlayer.currentPosition.coerceAtLeast(0L)
                                    val dur = exoPlayer.duration.takeIf { it > 0L } ?: 0L
                                    onSavePlaybackPosition(posMs, dur)
                                    coordinator.flushCacheNow()
                                    onSwitchToVr(posMs)
                                }
                            ) {
                                Text("VR", color = OkGreen, fontWeight = FontWeight.Bold)
                            }
                        }
                        TextButton(
                            contentPadding = compactPadding,
                            onClick = {
                                exportSnapshot = coordinator.exportCurrentSrt()
                                showExportDialog = true
                                controlInteractionTick++
                            }
                        ) {
                            Icon(
                                Icons.Filled.Download,
                                contentDescription = null,
                                tint = OkGreen,
                                modifier = Modifier.size(16.dp),
                            )
                            Spacer(Modifier.width(2.dp))
                            Text("SRT", color = OkGreen)
                        }
                        Spacer(Modifier.width(4.dp))
                    }
                }
            }
        }

        if (showExportDialog) {
            val snap = exportSnapshot
            val stem = SubtitleCacheStore.sanitizeStem(target.title)
            val hasDistinctPair = snap != null &&
                snap.translatedCues > 0 &&
                snap.translatedSrt.isNotBlank() &&
                snap.translatedSrt.trim() != snap.originalSrt.trim()
            AlertDialog(
                onDismissRequest = { showExportDialog = false },
                containerColor = BgCard,
                title = { Text("SRT 자막 내보내기") },
                text = {
                    if (snap == null || snap.totalCues <= 0) {
                        Text("아직 내보낼 자막이 없습니다. 잠시 후 다시 시도해 주세요.", color = TextMuted)
                    } else {
                        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text("인식 언어: ${snap.sourceLang} · 총 ${snap.totalCues}줄 (번역 ${snap.translatedCues}줄)")
                            Text(
                                text = if (hasDistinctPair) {
                                    "다운로드 저장 시 $stem.srt + $stem.${snap.sourceLang}.srt 페어로 저장됩니다."
                                } else {
                                    "다운로드/SnapSubPlayer/ 폴더에 SRT 파일로 저장됩니다."
                                },
                                style = MaterialTheme.typography.bodySmall,
                                color = TextMuted,
                            )
                            Text(
                                text = "중간 자막은 앱 내부(files/subtitles/)에 자동 보관되어 다시 열 때 즉시 복원됩니다.",
                                style = MaterialTheme.typography.bodySmall,
                                color = TextMuted,
                            )
                        }
                    }
                },
                confirmButton = {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (snap != null && snap.totalCues > 0) {
                            TextButton(onClick = {
                                showExportDialog = false
                                val suggestedName = if (hasDistinctPair) {
                                    "$stem.srt"
                                } else {
                                    "$stem.${snap.sourceLang}.srt"
                                }
                                saveSrtPicker.launch(suggestedName)
                            }) {
                                Text("위치 선택")
                            }
                            Button(onClick = {
                                showExportDialog = false
                                scope.launch {
                                    val res = withContext(Dispatchers.IO) {
                                        runCatching {
                                            SubtitleCacheStore.exportToDownloads(context, target.title, snap)
                                        }
                                    }
                                    res.onSuccess { files ->
                                        exportFeedback = "Download/SnapSubPlayer/ 저장 완료: ${files.joinToString(", ")}"
                                        exportIsError = false
                                    }.onFailure { err ->
                                        exportFeedback = "내보내기 실패: ${err.message}"
                                        exportIsError = true
                                    }
                                }
                            }) {
                                Text("다운로드 저장")
                            }
                        }
                    }
                },
                dismissButton = {
                    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        val canDeleteCache = !uiState.usingSidecarSrt && (
                            (snap != null && snap.totalCues > 0) ||
                                SubtitleCacheStore.hasCache(context, target.key)
                            )
                        if (canDeleteCache) {
                            TextButton(onClick = {
                                showExportDialog = false
                                coordinator.discardCachedSubtitles()
                                exportFeedback = "이 영상의 캐시 자막을 삭제했습니다. 다시 열면 새로 인식합니다."
                                exportIsError = false
                            }) {
                                Text("캐시 삭제", color = ErrRed)
                            }
                        }
                        TextButton(onClick = { showExportDialog = false }) {
                            Text("닫기")
                        }
                    }
                },
            )
        }
    }
}
