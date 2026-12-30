package com.snapsub.android.ui

import android.view.ViewGroup
import android.view.WindowManager
import android.widget.FrameLayout
import androidx.activity.compose.LocalActivity
import androidx.annotation.OptIn
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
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
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.ui.PlayerView
import com.snapsub.android.data.NasServer
import com.snapsub.android.data.PlayerSettings
import com.snapsub.android.data.nextKoreanStyle
import com.snapsub.android.data.styleLabelKo
import com.snapsub.android.engine.PlaybackSubtitleCoordinator
import com.snapsub.android.ui.theme.ErrRed
import com.snapsub.android.ui.theme.OkGreen
import kotlinx.coroutines.delay

@OptIn(UnstableApi::class)
@Composable
fun PlayerScreen(
    server: NasServer,
    mediaPath: String,
    title: String,
    settings: PlayerSettings,
    onSettingsChange: (PlayerSettings) -> Unit,
    onBack: () -> Unit,
) {
    val context = LocalContext.current
    val activity = LocalActivity.current

    val coordinator = remember(server.id, mediaPath) {
        PlaybackSubtitleCoordinator(context.applicationContext, server, mediaPath, settings)
    }
    val uiState by coordinator.state.collectAsState()

    val exoPlayer = remember {
        ExoPlayer.Builder(context).build().apply {
            playWhenReady = true
        }
    }
    var controlsVisible by remember { mutableStateOf(true) }
    var lastLoadedUrl by remember { mutableStateOf<String?>(null) }

    // Keep screen on during playback
    DisposableEffect(activity) {
        val window = activity?.window
        window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        onDispose {
            window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
    }

    DisposableEffect(coordinator) {
        coordinator.start()
        val listener = object : Player.Listener {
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
            exoPlayer.prepare()
            exoPlayer.playWhenReady = true
        }
    }

    LaunchedEffect(exoPlayer) {
        while (true) {
            coordinator.updatePlaybackPosition(exoPlayer.currentPosition / 1000.0)
            delay(50L)
        }
    }

    LaunchedEffect(controlsVisible) {
        if (controlsVisible) {
            delay(4500L)
            controlsVisible = false
        }
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color.Black)
            .clickable(
                indication = null,
                interactionSource = remember { MutableInteractionSource() },
            ) {
                controlsVisible = !controlsVisible
            }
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
                        controllerAutoShow = false
                        player = exoPlayer
                    }
                },
                update = { view ->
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

        // Subtitle Overlay
        val sub = uiState.activeSubtitle
        if (sub.visible) {
            val origText = sub.original.trim()
            val trText = sub.translated?.trim().orEmpty()
            val hasDistinctPair = trText.isNotEmpty() && trText != origText
            Column(
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .padding(horizontal = 24.dp, vertical = 72.dp),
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
        if (controlsVisible) {
            Surface(
                color = Color.Black.copy(alpha = 0.68f),
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .fillMaxWidth(),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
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
                                text = title,
                                color = Color.White,
                                style = MaterialTheme.typography.titleSmall,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            val bufLabel = if (uiState.bufferAheadS > 0.5) {
                                " · 버퍼 +${uiState.bufferAheadS.toInt()}s"
                            } else ""
                            Text(
                                text = "${uiState.statusText}$bufLabel",
                                color = if (uiState.errorText != null) ErrRed else OkGreen,
                                style = MaterialTheme.typography.labelSmall,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        TextButton(onClick = {
                            coordinator.toggleBilingual()
                            onSettingsChange(settings.copy(bilingual = !uiState.bilingual))
                        }) {
                            Text(
                                if (uiState.bilingual) "병기 ON" else "병기",
                                color = if (uiState.bilingual) OkGreen else Color.White,
                            )
                        }
                        TextButton(onClick = {
                            val nextStyle = nextKoreanStyle(uiState.style)
                            coordinator.setStyle(nextStyle)
                            onSettingsChange(settings.copy(style = nextStyle))
                        }) {
                            Text(styleLabelKo(uiState.style), color = Color.White)
                        }
                        TextButton(onClick = {
                            coordinator.adjustFontSize(-2)
                            onSettingsChange(settings.copy(fontSizeSp = (uiState.fontSizeSp - 2).coerceIn(14, 34)))
                        }) {
                            Text("A-", color = Color.White)
                        }
                        TextButton(onClick = {
                            coordinator.adjustFontSize(2)
                            onSettingsChange(settings.copy(fontSizeSp = (uiState.fontSizeSp + 2).coerceIn(14, 34)))
                        }) {
                            Text("A+", color = Color.White)
                        }
                        Spacer(Modifier.width(4.dp))
                    }
                }
            }
        }
    }
}
