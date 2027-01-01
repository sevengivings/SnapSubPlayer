package com.snapsub.android.vr

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.PorterDuff
import android.graphics.RectF
import android.graphics.Typeface
import android.text.TextPaint
import java.nio.ByteBuffer
import java.nio.ByteOrder

class VrToastRenderer {
    companion object {
        const val WIDTH = 960
        const val HEIGHT = 140
        private const val BYTE_SIZE = WIDTH * HEIGHT * 4
    }

    private val bitmap: Bitmap = Bitmap.createBitmap(WIDTH, HEIGHT, Bitmap.Config.ARGB_8888)
    private val canvas: Canvas = Canvas(bitmap)
    val pixelBuffer: ByteBuffer = ByteBuffer.allocateDirect(BYTE_SIZE).order(ByteOrder.nativeOrder())

    private var lastKey: String? = null

    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
        color = Color.argb(198, 10, 14, 22)
    }
    private val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 2.5f
        color = Color.argb(180, 74, 210, 255)
    }
    private val titlePaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.rgb(228, 246, 255)
        textSize = 32f
        textAlign = Paint.Align.CENTER
        typeface = Typeface.create(Typeface.DEFAULT, Typeface.BOLD)
        setShadowLayer(4f, 0f, 2f, Color.argb(220, 0, 0, 0))
    }
    private val helpPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.argb(235, 206, 216, 228)
        textSize = 24f
        textAlign = Paint.Align.CENTER
        typeface = Typeface.DEFAULT
        setShadowLayer(3f, 0f, 1.5f, Color.argb(220, 0, 0, 0))
    }

    fun renderIfChanged(title: String, help: String, visible: Boolean): Boolean {
        val key = if (!visible) "HIDDEN" else "$title|$help"
        if (key == lastKey) return false
        lastKey = key

        canvas.drawColor(Color.TRANSPARENT, PorterDuff.Mode.CLEAR)

        if (visible && (title.isNotBlank() || help.isNotBlank())) {
            val titleW = titlePaint.measureText(title)
            val helpW = helpPaint.measureText(help)
            val pillW = (maxOf(titleW, helpW) + 72f).coerceIn(360f, WIDTH - 32f)
            val pillH = 104f
            val left = (WIDTH - pillW) * 0.5f
            val top = (HEIGHT - pillH) * 0.5f
            val rect = RectF(left, top, left + pillW, top + pillH)

            canvas.drawRoundRect(rect, 22f, 22f, bgPaint)
            canvas.drawRoundRect(rect, 22f, 22f, borderPaint)

            val cx = WIDTH * 0.5f
            val titleFm = titlePaint.fontMetrics
            val helpFm = helpPaint.fontMetrics
            val titleY = top + 40f - (titleFm.ascent + titleFm.descent) * 0.25f
            val helpY = top + 78f - (helpFm.ascent + helpFm.descent) * 0.25f
            canvas.drawText(title, cx, titleY, titlePaint)
            canvas.drawText(help, cx, helpY, helpPaint)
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
