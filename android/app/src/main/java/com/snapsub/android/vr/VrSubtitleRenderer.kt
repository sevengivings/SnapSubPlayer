package com.snapsub.android.vr

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.PorterDuff
import android.graphics.RectF
import android.graphics.Typeface
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import java.nio.ByteBuffer
import java.nio.ByteOrder

data class VrSubtitleState(
    val original: String,
    val translated: String,
    val visible: Boolean,
    val bilingual: Boolean,
    val hasTranslator: Boolean,
    val fontSizeSp: Int,
)

class VrSubtitleRenderer {
    companion object {
        const val WIDTH = 1280
        const val HEIGHT = 280
        private const val BYTE_SIZE = WIDTH * HEIGHT * 4
    }

    private val bitmap: Bitmap = Bitmap.createBitmap(WIDTH, HEIGHT, Bitmap.Config.ARGB_8888)
    private val canvas: Canvas = Canvas(bitmap)
    val pixelBuffer: ByteBuffer = ByteBuffer.allocateDirect(BYTE_SIZE).order(ByteOrder.nativeOrder())

    private var lastKey: String? = null

    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
    }
    private val origPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.argb(235, 216, 220, 226)
        typeface = Typeface.DEFAULT
        setShadowLayer(4f, 0f, 2f, Color.argb(220, 0, 0, 0))
    }
    private val mainPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        typeface = Typeface.create(Typeface.DEFAULT, Typeface.BOLD)
        setShadowLayer(5f, 0f, 2f, Color.argb(230, 0, 0, 0))
    }

    fun renderIfChanged(state: VrSubtitleState): Boolean {
        val key = if (!state.visible) {
            "HIDDEN"
        } else {
            "${state.original}|${state.translated}|${state.bilingual}|${state.hasTranslator}|${state.fontSizeSp}"
        }
        if (key == lastKey) return false
        lastKey = key

        canvas.drawColor(Color.TRANSPARENT, PorterDuff.Mode.CLEAR)

        if (state.visible) {
            val orig = state.original.trim()
            val tr = state.translated.trim()
            val hasPair = tr.isNotEmpty() && tr != orig

            val topText: String?
            val bottomText: String
            if (state.bilingual && hasPair) {
                topText = orig
                bottomText = tr
            } else if (tr.isNotEmpty()) {
                topText = null
                bottomText = tr
            } else {
                topText = null
                bottomText = orig
            }

            if (bottomText.isNotBlank() || !topText.isNullOrBlank()) {
                val baseSize = (state.fontSizeSp * 2.15f).coerceIn(30f, 62f)
                mainPaint.textSize = baseSize
                mainPaint.color = if (tr.isEmpty() && state.hasTranslator) {
                    Color.rgb(200, 216, 232)
                } else {
                    Color.WHITE
                }
                origPaint.textSize = (baseSize * 0.68f).coerceAtLeast(22f)

                val maxTextW = WIDTH - 140
                val mainLayout = StaticLayout.Builder
                    .obtain(bottomText, 0, bottomText.length, mainPaint, maxTextW)
                    .setAlignment(Layout.Alignment.ALIGN_CENTER)
                    .setLineSpacing(4f, 1.0f)
                    .setIncludePad(false)
                    .setMaxLines(2)
                    .build()

                val origLayout = topText?.let {
                    StaticLayout.Builder
                        .obtain(it, 0, it.length, origPaint, maxTextW)
                        .setAlignment(Layout.Alignment.ALIGN_CENTER)
                        .setLineSpacing(2f, 1.0f)
                        .setIncludePad(false)
                        .setMaxLines(2)
                        .build()
                }

                val maxLineW = maxOf(
                    layoutMaxWidth(mainLayout),
                    origLayout?.let { layoutMaxWidth(it) } ?: 0f,
                )
                val gap = if (origLayout != null) 8f else 0f
                val contentH = (origLayout?.height ?: 0) + gap + mainLayout.height
                val padH = 34f
                val padV = 16f
                val pillW = (maxLineW + padH * 2f).coerceAtMost(WIDTH - 40f)
                val pillH = (contentH + padV * 2f).coerceAtMost(HEIGHT - 24f)
                val topY = (HEIGHT - pillH) * 0.5f
                val leftX = (WIDTH - pillW) * 0.5f

                bgPaint.color = Color.argb(176, 8, 10, 14)
                canvas.drawRoundRect(RectF(leftX, topY, leftX + pillW, topY + pillH), 18f, 18f, bgPaint)

                var y = topY + padV
                val layoutLeft = (WIDTH - maxTextW) * 0.5f
                if (origLayout != null) {
                    canvas.save()
                    canvas.translate(layoutLeft, y)
                    origLayout.draw(canvas)
                    canvas.restore()
                    y += origLayout.height + gap
                }
                canvas.save()
                canvas.translate(layoutLeft, y)
                mainLayout.draw(canvas)
                canvas.restore()
            }
        }

        pixelBuffer.rewind()
        bitmap.copyPixelsToBuffer(pixelBuffer)
        pixelBuffer.rewind()
        return true
    }

    private fun layoutMaxWidth(layout: StaticLayout): Float {
        var maxW = 0f
        for (i in 0 until layout.lineCount) {
            val w = layout.getLineWidth(i)
            if (w > maxW) maxW = w
        }
        return maxW
    }

    fun release() {
        bitmap.recycle()
    }
}
