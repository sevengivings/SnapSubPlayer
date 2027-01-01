package com.snapsub.android.vr

data class VrFormatPreset(
    val projectionType: Int,
    val stereoMode: Int,
)

object VrFormatDetector {
    fun detect(titleOrPath: String): VrFormatPreset {
        val raw = titleOrPath.lowercase()
        val tokens = raw.split(Regex("[^a-z0-9]+")).filter { it.isNotEmpty() }.toSet()

        fun hasAny(vararg words: String): Boolean = words.any { it in tokens || raw.contains(it) }

        val stereoTb = hasAny("tb", "ou", "htb", "tab", "3dv", "topbottom", "overunder", "3d-tb", "3d_tb")
        val stereoMono = hasAny("mono", "2d") && !hasAny("sbs", "lr", "3dh", "hsbs", "tb", "ou", "htb")
        val stereoSbs = hasAny("sbs", "hsbs", "lr", "3dh", "sidebyside", "sbs_lr", "sbs-lr")

        val isFisheye200 = hasAny("mkx200", "fisheye200", "200deg", "vrca220", "mkx220")
        val isFisheye190 = hasAny("rf52", "fisheye190", "190deg", "canon190")
        val isFisheye180 = hasAny("fisheye", "fisheye180", "f180", "180deg_fe")

        if (isFisheye200 || isFisheye190 || isFisheye180) {
            val proj = when {
                isFisheye200 -> VrNativeBridge.PROJ_FISHEYE_200
                isFisheye190 -> VrNativeBridge.PROJ_FISHEYE_190
                else -> VrNativeBridge.PROJ_FISHEYE_180
            }
            val stereo = when {
                stereoTb -> VrNativeBridge.STEREO_TB
                stereoMono -> VrNativeBridge.STEREO_MONO
                else -> VrNativeBridge.STEREO_SBS_LR
            }
            return VrFormatPreset(proj, stereo)
        }

        val is360 = hasAny("360x180", "360deg", "equirect360") || "360" in tokens || "vr360" in tokens
        if (is360) {
            val stereo = when {
                stereoTb -> VrNativeBridge.STEREO_TB
                stereoSbs -> VrNativeBridge.STEREO_SBS_LR
                else -> VrNativeBridge.STEREO_MONO
            }
            return VrFormatPreset(VrNativeBridge.PROJ_360, stereo)
        }

        val is180 = hasAny("180x180", "vr180", "180deg") || "180" in tokens
        val isFlat3d = ("hsbs" in tokens || "htb" in tokens || ("3d" in tokens && (stereoSbs || stereoTb))) && !is180
        if (isFlat3d) {
            val stereo = if (stereoTb) VrNativeBridge.STEREO_TB else VrNativeBridge.STEREO_SBS_LR
            return VrFormatPreset(VrNativeBridge.PROJ_FLAT, stereo)
        }

        if (is180 || stereoSbs || stereoTb) {
            val stereo = when {
                stereoTb -> VrNativeBridge.STEREO_TB
                stereoMono -> VrNativeBridge.STEREO_MONO
                else -> VrNativeBridge.STEREO_SBS_LR
            }
            return VrFormatPreset(VrNativeBridge.PROJ_180, stereo)
        }

        // Default for VR player: 180° SBS (L/R)
        return VrFormatPreset(VrNativeBridge.PROJ_180, VrNativeBridge.STEREO_SBS_LR)
    }
}
