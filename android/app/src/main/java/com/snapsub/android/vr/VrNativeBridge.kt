package com.snapsub.android.vr

import java.nio.ByteBuffer

object VrNativeBridge {
    const val PROJ_180 = 0
    const val PROJ_360 = 1
    const val PROJ_FISHEYE_180 = 2
    const val PROJ_FISHEYE_190 = 3
    const val PROJ_FISHEYE_200 = 4
    const val PROJ_FLAT = 5
    const val PROJ_COUNT = 6

    const val STEREO_SBS_LR = 0
    const val STEREO_SBS_RL = 1
    const val STEREO_TB = 2
    const val STEREO_MONO = 3
    const val STEREO_COUNT = 4

    const val FILTER_MOIRE = 0
    const val FILTER_BALANCED = 1
    const val FILTER_SHARP = 2
    const val FILTER_AUTO = 3
    const val FILTER_COUNT = 4

    const val SUB_EYE_BOTH = 0
    const val SUB_EYE_RIGHT = 1
    const val SUB_EYE_LEFT = 2
    const val SUB_EYE_COUNT = 3

    const val ACTION_PLAY_PAUSE = 1
    const val ACTION_EXIT = 2
    const val ACTION_CYCLE_MODE = 3
    const val ACTION_RECENTER = 4
    const val ACTION_SEEK = 5
    const val ACTION_SUB_ANGLE = 6
    const val ACTION_SUB_DEPTH = 7
    const val ACTION_TOGGLE_BILINGUAL = 9
    const val ACTION_OSC_OPENED = 10
    const val ACTION_XR_QUIT = 11
    const val ACTION_CYCLE_STEREO = 12
    const val ACTION_HAND_HINT = 13

    init {
        System.loadLibrary("snapsub_vr")
    }

    fun projectionLabel(proj: Int): String = when (proj) {
        PROJ_180 -> "180°"
        PROJ_360 -> "360°"
        PROJ_FISHEYE_180 -> "어안 180°"
        PROJ_FISHEYE_190 -> "어안 190°"
        PROJ_FISHEYE_200 -> "어안 200°"
        PROJ_FLAT -> "평면 극장"
        else -> "180°"
    }

    fun stereoLabel(stereo: Int): String = when (stereo) {
        STEREO_SBS_LR -> "SBS (L/R)"
        STEREO_SBS_RL -> "SBS (R/L)"
        STEREO_TB -> "TB (상/하)"
        STEREO_MONO -> "모노 (2D)"
        else -> "SBS (L/R)"
    }

    fun qualityFilterLabel(filter: Int): String = when (filter) {
        FILTER_AUTO -> "화질: 자동"
        FILTER_MOIRE -> "화질: 모아레 억제"
        FILTER_BALANCED -> "화질: 균형"
        FILTER_SHARP -> "화질: 선명하게"
        else -> "화질: 자동"
    }

    fun subEyeModeLabel(mode: Int): String = when (mode) {
        SUB_EYE_RIGHT -> "자막: 오른눈"
        SUB_EYE_LEFT -> "자막: 왼눈"
        else -> "자막: 양안"
    }

    external fun nativeStart(activity: VrPlayerActivity): Long
    external fun nativeStop(handle: Long)
    external fun nativeSetDirectVideoReady(handle: Long, ready: Boolean, width: Int, height: Int)
    external fun nativeIsDirectCompositorSupported(handle: Long): Boolean
    external fun nativeUpdateSubBitmap(
        handle: Long,
        rgbaBuffer: ByteBuffer,
        width: Int,
        height: Int,
        visible: Boolean,
    )
    external fun nativeUpdateToastBitmap(
        handle: Long,
        rgbaBuffer: ByteBuffer,
        width: Int,
        height: Int,
        visible: Boolean,
    )
    external fun nativeUpdateOscBitmap(
        handle: Long,
        rgbaBuffer: ByteBuffer,
        width: Int,
        height: Int,
    )
    external fun nativeSetOscVisible(handle: Long, visible: Boolean)
    external fun nativeSetDisplayConfig(
        handle: Long,
        projectionType: Int,
        stereoMode: Int,
        subDistanceM: Float,
        subPitchDeg: Float,
        headFollow: Boolean,
    )
    external fun nativeSetQualityFilter(handle: Long, filterMode: Int)
    external fun nativeSetSubEyeMode(handle: Long, eyeMode: Int)
    external fun nativeRecenter(handle: Long)
}
