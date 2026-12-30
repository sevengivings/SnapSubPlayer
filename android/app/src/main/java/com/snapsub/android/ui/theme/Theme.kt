package com.snapsub.android.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

val BgPanel = Color(0xFF12161D)
val BgCard = Color(0xFF1B212C)
val BgCardAlt = Color(0xFF212936)
val BorderSlate = Color(0xFF2D384A)
val AccentBlue = Color(0xFF3378D6)
val TextMain = Color(0xFFECF0F6)
val TextMuted = Color(0xFF94A1B4)
val OkGreen = Color(0xFF5CD68E)
val WarnAmber = Color(0xFFF5BE60)
val ErrRed = Color(0xFFFF7676)

private val SnapSubDarkColors = darkColorScheme(
    primary = AccentBlue,
    onPrimary = Color.White,
    background = BgPanel,
    onBackground = TextMain,
    surface = BgCard,
    onSurface = TextMain,
    surfaceVariant = BgCardAlt,
    onSurfaceVariant = TextMuted,
    outline = BorderSlate,
    error = ErrRed,
)

@Composable
fun SnapSubTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = SnapSubDarkColors,
        content = content,
    )
}
