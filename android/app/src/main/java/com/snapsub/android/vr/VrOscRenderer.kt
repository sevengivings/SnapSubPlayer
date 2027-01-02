package com.snapsub.android.vr

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.PorterDuff
import android.graphics.RectF
import android.graphics.Typeface
import android.text.TextPaint
import android.text.TextUtils
import com.snapsub.android.data.styleLabelKo
import com.snapsub.android.local.LocalVideoStore
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.roundToInt

data class VrOscState(
    val title: String,
    val statusText: String,
    val bufferAheadS: Double,
    val errorText: String?,
    val isPlaying: Boolean,
    val positionMs: Long,
    val durationMs: Long,
    val projectionType: Int,
    val stereoMode: Int,
    val subDistanceM: Float,
    val subPitchDeg: Float,
    val fontSizeSp: Int,
    val headFollow: Boolean,
    val hasTranslator: Boolean,
    val bilingual: Boolean,
    val style: String,
    val cursorHit: Boolean,
    val cursorU: Float,
    val cursorV: Float,
    val isDraggingSeek: Boolean,
    val seekPreviewFraction: Float?,
    val directHqActive: Boolean = false,
    val qualityFilter: Int = VrNativeBridge.FILTER_AUTO,
    val subEyeMode: Int = 0,
    val streamInfoText: String? = null,
)

sealed class OscHit {
    data class Button(val id: String) : OscHit()
    data class SeekBar(val fraction: Float) : OscHit()
    data object None : OscHit()
}

private data class OscButton(
    val id: String,
    val label: String,
    val rect: RectF,
    val accent: Boolean = false,
    val danger: Boolean = false,
    val active: Boolean = false,
    val isLabelOnly: Boolean = false,
)

class VrOscRenderer {
    companion object {
        const val WIDTH = 1280
        const val HEIGHT = 480
        private const val BYTE_SIZE = WIDTH * HEIGHT * 4

        const val BTN_EXIT = "exit"
        const val BTN_SEEK_M60 = "seek_m60"
        const val BTN_SEEK_M10 = "seek_m10"
        const val BTN_PLAY_PAUSE = "play_pause"
        const val BTN_SEEK_P10 = "seek_p10"
        const val BTN_SEEK_P60 = "seek_p60"
        const val BTN_PROJ = "proj"
        const val BTN_STEREO = "stereo"
        const val BTN_RECENTER = "recenter"
        const val BTN_DEPTH_M = "depth_m"
        const val BTN_DEPTH_P = "depth_p"
        const val BTN_ANGLE_DN = "angle_dn"
        const val BTN_ANGLE_UP = "angle_up"
        const val BTN_FONT_M = "font_m"
        const val BTN_FONT_P = "font_p"
        const val BTN_FOLLOW = "follow"
        const val BTN_QUALITY = "quality"
        const val BTN_SUB_EYE = "sub_eye"
        const val BTN_BILINGUAL = "bilingual"
        const val BTN_STYLE = "style"
        const val BTN_CLOSE = "close"

        private val SEEK_HIT_RECT = RectF(152f, 92f, 1128f, 164f)
        private val SEEK_TRACK_RECT = RectF(152f, 121f, 1128f, 135f)
    }

    private val bitmap: Bitmap = Bitmap.createBitmap(WIDTH, HEIGHT, Bitmap.Config.ARGB_8888)
    private val canvas: Canvas = Canvas(bitmap)
    val pixelBuffer: ByteBuffer = ByteBuffer.allocateDirect(BYTE_SIZE).order(ByteOrder.nativeOrder())

    private var lastKey: String? = null
    private var currentButtons: List<OscButton> = emptyList()

    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 2.5f
    }
    private val titlePaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        textSize = 26f
        typeface = Typeface.create(Typeface.DEFAULT, Typeface.BOLD)
    }
    private val statusPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.rgb(120, 226, 160)
        textSize = 20f
        typeface = Typeface.DEFAULT
    }
    private val btnTextPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        textSize = 22f
        textAlign = Paint.Align.CENTER
        typeface = Typeface.create(Typeface.DEFAULT, Typeface.BOLD)
    }
    private val timePaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.argb(235, 224, 232, 240)
        textSize = 22f
        typeface = Typeface.MONOSPACE
    }
    private val hintPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.argb(190, 180, 196, 214)
        textSize = 18f
        textAlign = Paint.Align.CENTER
    }

    private fun buildButtons(state: VrOscState): List<OscButton> {
        val list = mutableListOf<OscButton>()

        // Header Exit button
        list += OscButton(BTN_EXIT, "나가기", RectF(1122f, 20f, 1246f, 74f), danger = true)

        // Row 1: Playback
        val r1Top = 178f
        val r1Bot = 246f
        list += OscButton(BTN_SEEK_M60, "-60s", RectF(120f, r1Top, 280f, r1Bot))
        list += OscButton(BTN_SEEK_M10, "-10s", RectF(296f, r1Top, 456f, r1Bot))
        list += OscButton(
            BTN_PLAY_PAUSE,
            if (state.isPlaying) "❚❚ 일시정지" else "▶ 재생",
            RectF(476f, r1Top, 804f, r1Bot),
            accent = true,
        )
        list += OscButton(BTN_SEEK_P10, "+10s", RectF(824f, r1Top, 984f, r1Bot))
        list += OscButton(BTN_SEEK_P60, "+60s", RectF(1000f, r1Top, 1160f, r1Bot))

        // Row 2: VR Projection x Stereo & Subtitle position
        val r2Top = 262f
        val r2Bot = 326f
        val projLabel = VrNativeBridge.projectionLabel(state.projectionType)
        val stereoLabel = VrNativeBridge.stereoLabel(state.stereoMode)
        val depthLabel = String.format("%.1fm", state.subDistanceM)
        val angleLabel = "${state.subPitchDeg.roundToInt()}°"
        list += OscButton(BTN_PROJ, projLabel, RectF(34f, r2Top, 222f, r2Bot))
        list += OscButton(BTN_STEREO, stereoLabel, RectF(234f, r2Top, 402f, r2Bot))
        list += OscButton(BTN_RECENTER, "정면 맞춤", RectF(414f, r2Top, 552f, r2Bot))
        list += OscButton(BTN_DEPTH_M, "거리 -", RectF(570f, r2Top, 658f, r2Bot))
        list += OscButton("lbl_depth", depthLabel, RectF(666f, r2Top, 774f, r2Bot), isLabelOnly = true)
        list += OscButton(BTN_DEPTH_P, "거리 +", RectF(782f, r2Top, 870f, r2Bot))
        list += OscButton(BTN_ANGLE_DN, "높이 ▼", RectF(888f, r2Top, 986f, r2Bot))
        list += OscButton("lbl_angle", "높이 $angleLabel", RectF(994f, r2Top, 1138f, r2Bot), isLabelOnly = true)
        list += OscButton(BTN_ANGLE_UP, "높이 ▲", RectF(1146f, r2Top, 1246f, r2Bot))

        // Row 3: Subtitle options & quality filter
        val r3Top = 342f
        val r3Bot = 406f
        list += OscButton(BTN_FONT_M, "A-", RectF(34f, r3Top, 98f, r3Bot))
        list += OscButton("lbl_font", "크기 ${state.fontSizeSp}", RectF(104f, r3Top, 192f, r3Bot), isLabelOnly = true)
        list += OscButton(BTN_FONT_P, "A+", RectF(198f, r3Top, 262f, r3Bot))
        list += OscButton(
            BTN_SUB_EYE,
            VrNativeBridge.subEyeModeLabel(state.subEyeMode),
            RectF(272f, r3Top, 424f, r3Bot),
            active = state.subEyeMode != VrNativeBridge.SUB_EYE_BOTH,
        )
        list += OscButton(
            BTN_FOLLOW,
            if (state.headFollow) "시선추적" else "정면고정",
            RectF(434f, r3Top, 560f, r3Bot),
            active = state.headFollow,
        )
        list += OscButton(
            BTN_QUALITY,
            VrNativeBridge.qualityFilterLabel(state.qualityFilter),
            RectF(568f, r3Top, 762f, r3Bot),
        )
        if (state.hasTranslator) {
            list += OscButton(
                BTN_BILINGUAL,
                if (state.bilingual) "병기 ON" else "병기 OFF",
                RectF(772f, r3Top, 904f, r3Bot),
                active = state.bilingual,
            )
            list += OscButton(
                BTN_STYLE,
                styleLabelKo(state.style),
                RectF(914f, r3Top, 1046f, r3Bot),
            )
        }
        list += OscButton(BTN_CLOSE, "OSC 닫기", RectF(1104f, r3Top, 1246f, r3Bot))

        return list
    }

    fun hitTest(u: Float, v: Float): OscHit {
        val x = u * WIDTH
        val y = v * HEIGHT
        if (SEEK_HIT_RECT.contains(x, y)) {
            val frac = ((x - SEEK_TRACK_RECT.left) / SEEK_TRACK_RECT.width()).coerceIn(0f, 1f)
            return OscHit.SeekBar(frac)
        }
        for (btn in currentButtons) {
            if (!btn.isLabelOnly && btn.rect.contains(x, y)) {
                return OscHit.Button(btn.id)
            }
        }
        return OscHit.None
    }

    fun renderIfChanged(state: VrOscState): Boolean {
        val posSec = state.positionMs / 1000L
        val durSec = state.durationMs / 1000L
        val depthKey = (state.subDistanceM * 10f).roundToInt()
        val angleKey = state.subPitchDeg.roundToInt()
        val cx = if (state.cursorHit) (state.cursorU * WIDTH / 4f).roundToInt() else -1
        val cy = if (state.cursorHit) (state.cursorV * HEIGHT / 4f).roundToInt() else -1
        val previewKey = state.seekPreviewFraction?.let { (it * 200f).roundToInt() } ?: -1

        val key = buildString {
            append(state.title).append('|')
            append(state.statusText).append('|')
            append(state.bufferAheadS.toInt()).append('|')
            append(state.errorText.orEmpty()).append('|')
            append(state.isPlaying).append('|')
            append(posSec).append('/').append(durSec).append('|')
            append(state.projectionType).append('/').append(state.stereoMode).append('|')
            append(depthKey).append('|')
            append(angleKey).append('|')
            append(state.fontSizeSp).append('|')
            append(state.headFollow).append('|')
            append(state.hasTranslator).append('|')
            append(state.bilingual).append('|')
            append(state.style).append('|')
            append(cx).append(',').append(cy).append('|')
            append(state.isDraggingSeek).append('|')
            append(previewKey).append('|')
            append(state.directHqActive).append('|')
            append(state.qualityFilter).append('|')
            append(state.subEyeMode).append('|')
            append(state.streamInfoText.orEmpty())
        }
        if (key == lastKey) return false
        lastKey = key

        val buttons = buildButtons(state)
        currentButtons = buttons

        val hoverHit = if (state.cursorHit) hitTest(state.cursorU, state.cursorV) else OscHit.None
        val hoveredBtnId = (hoverHit as? OscHit.Button)?.id
        val hoveringSeek = hoverHit is OscHit.SeekBar

        canvas.drawColor(Color.TRANSPARENT, PorterDuff.Mode.CLEAR)

        // Outer translucent glass panel
        val panel = RectF(8f, 8f, WIDTH - 8f, HEIGHT - 8f)
        fillPaint.color = Color.argb(226, 15, 20, 29)
        canvas.drawRoundRect(panel, 28f, 28f, fillPaint)
        strokePaint.color = Color.argb(120, 96, 130, 170)
        canvas.drawRoundRect(panel, 28f, 28f, strokePaint)

        // Header title & status
        val ellipsizedTitle = TextUtils.ellipsize(state.title, titlePaint, 620f, TextUtils.TruncateAt.END).toString()
        canvas.drawText(ellipsizedTitle, 38f, 56f, titlePaint)

        val bufLabel = if (state.bufferAheadS > 0.5) " · 버퍼 +${state.bufferAheadS.toInt()}s" else ""
        val streamLabel = state.streamInfoText?.let { " · $it" }.orEmpty()
        val hqLabel = if (state.directHqActive) " · 직결 HQ" else " · GLES HQ"
        val statusMsg = if (!state.errorText.isNullOrBlank()) {
            "오류: ${state.errorText}"
        } else {
            "${state.statusText}$bufLabel$streamLabel$hqLabel"
        }
        statusPaint.color = if (!state.errorText.isNullOrBlank()) Color.rgb(255, 118, 118) else Color.rgb(120, 226, 160)
        val ellipsizedStatus = TextUtils.ellipsize(statusMsg, statusPaint, 430f, TextUtils.TruncateAt.END).toString()
        canvas.drawText(ellipsizedStatus, 670f, 55f, statusPaint)

        // Seek Bar
        val dur = state.durationMs.coerceAtLeast(1L)
        val baseFrac = if (state.durationMs > 0L) {
            (state.positionMs.toFloat() / dur.toFloat()).coerceIn(0f, 1f)
        } else 0f
        val shownFrac = state.seekPreviewFraction ?: baseFrac

        timePaint.textAlign = Paint.Align.RIGHT
        canvas.drawText(LocalVideoStore.formatDuration(state.positionMs.coerceAtLeast(0L)), 134f, 136f, timePaint)
        timePaint.textAlign = Paint.Align.LEFT
        val durText = if (state.durationMs > 0L) LocalVideoStore.formatDuration(state.durationMs) else "--:--"
        canvas.drawText(durText, 1146f, 136f, timePaint)

        fillPaint.color = Color.argb(180, 62, 74, 92)
        canvas.drawRoundRect(SEEK_TRACK_RECT, 7f, 7f, fillPaint)

        val fillRight = SEEK_TRACK_RECT.left + SEEK_TRACK_RECT.width() * shownFrac
        fillPaint.color = if (hoveringSeek || state.isDraggingSeek) Color.rgb(56, 189, 248) else Color.rgb(79, 146, 255)
        canvas.drawRoundRect(RectF(SEEK_TRACK_RECT.left, SEEK_TRACK_RECT.top, fillRight, SEEK_TRACK_RECT.bottom), 7f, 7f, fillPaint)

        val knobRadius = if (hoveringSeek || state.isDraggingSeek) 15f else 11f
        fillPaint.color = Color.WHITE
        canvas.drawCircle(fillRight, SEEK_TRACK_RECT.centerY(), knobRadius, fillPaint)

        if (hoverHit is OscHit.SeekBar && state.durationMs > 0L) {
            val hx = SEEK_TRACK_RECT.left + SEEK_TRACK_RECT.width() * hoverHit.fraction
            val previewMs = (hoverHit.fraction * state.durationMs).toLong()
            val previewStr = LocalVideoStore.formatDuration(previewMs)
            fillPaint.color = Color.argb(230, 12, 18, 28)
            val badge = RectF(hx - 48f, 74f, hx + 48f, 108f)
            canvas.drawRoundRect(badge, 10f, 10f, fillPaint)
            btnTextPaint.textSize = 18f
            btnTextPaint.color = Color.rgb(125, 211, 252)
            canvas.drawText(previewStr, hx, 97f, btnTextPaint)
        }

        // Buttons
        btnTextPaint.textSize = 22f
        for (btn in buttons) {
            val isHovered = btn.id == hoveredBtnId
            if (btn.isLabelOnly) {
                fillPaint.color = Color.argb(120, 24, 32, 46)
                canvas.drawRoundRect(btn.rect, 12f, 12f, fillPaint)
                btnTextPaint.color = Color.rgb(203, 213, 225)
            } else {
                fillPaint.color = when {
                    btn.danger && isHovered -> Color.rgb(210, 62, 62)
                    btn.danger -> Color.argb(210, 153, 40, 40)
                    btn.accent && isHovered -> Color.rgb(56, 152, 255)
                    btn.accent -> Color.rgb(37, 99, 235)
                    btn.active && isHovered -> Color.rgb(22, 163, 120)
                    btn.active -> Color.argb(220, 16, 122, 92)
                    isHovered -> Color.argb(240, 66, 84, 112)
                    else -> Color.argb(220, 38, 48, 66)
                }
                canvas.drawRoundRect(btn.rect, 14f, 14f, fillPaint)
                if (isHovered) {
                    strokePaint.color = Color.rgb(56, 189, 248)
                    canvas.drawRoundRect(btn.rect, 14f, 14f, strokePaint)
                }
                btnTextPaint.color = Color.WHITE
            }
            val fm = btnTextPaint.fontMetrics
            val textY = btn.rect.centerY() - (fm.ascent + fm.descent) * 0.5f
            canvas.drawText(btn.label, btn.rect.centerX(), textY, btnTextPaint)
        }

        // Footer hint
        canvas.drawText(
            "오른쪽 그립 누른 채 이동: 화면 이동  ·  바깥 클릭: OSC 닫기  ·  [A] 재생  [B] 나가기  [Y] 정면 맞춤",
            WIDTH * 0.5f,
            448f,
            hintPaint,
        )

        // Laser cursor dot
        if (state.cursorHit) {
            val dotX = state.cursorU * WIDTH
            val dotY = state.cursorV * HEIGHT
            fillPaint.color = Color.argb(140, 56, 189, 248)
            canvas.drawCircle(dotX, dotY, 13f, fillPaint)
            fillPaint.color = Color.WHITE
            canvas.drawCircle(dotX, dotY, 6f, fillPaint)
        }

        pixelBuffer.rewind()
        bitmap.copyPixelsToBuffer(pixelBuffer)
        pixelBuffer.rewind()
        return true
    }

    fun release() {
        bitmap.recycle()
    }
}
