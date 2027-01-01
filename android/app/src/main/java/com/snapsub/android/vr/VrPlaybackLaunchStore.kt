package com.snapsub.android.vr

import com.snapsub.android.data.PlaybackTarget
import com.snapsub.android.data.PlayerSettings

data class VrLaunchRequest(
    val target: PlaybackTarget,
    val settings: PlayerSettings,
    val initialResumePositionMs: Long = 0L,
    val initialProjectionType: Int? = null,
    val initialStereoMode: Int? = null,
)

object VrPlaybackLaunchStore {
    @Volatile
    var current: VrLaunchRequest? = null
}
