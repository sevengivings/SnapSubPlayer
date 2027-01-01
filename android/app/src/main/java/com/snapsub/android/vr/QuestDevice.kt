package com.snapsub.android.vr

import android.content.Context
import android.os.Build

object QuestDevice {
    fun isQuestDevice(context: Context): Boolean {
        val pm = context.packageManager
        if (pm.hasSystemFeature("oculus.hardware.standalone_vr") ||
            pm.hasSystemFeature("horizonos.software.horizon_os")
        ) {
            return true
        }
        val mfr = Build.MANUFACTURER.orEmpty().lowercase()
        return mfr == "oculus" || mfr == "meta"
    }
}
