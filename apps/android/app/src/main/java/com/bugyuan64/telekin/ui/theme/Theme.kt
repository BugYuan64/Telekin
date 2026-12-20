package com.bugyuan64.telekin.ui.theme

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * Semantic color tokens for the Android control UI.
 *
 * 手绘墨线极简风：米白纸面 #FCFBF9、粗墨线 #0A0A0A，唯一强调色亮蓝 #1E90FF
 * 仅用于关键操作与视觉焦点；扁平无阴影、无渐变、无玻璃效果。
 */
@Immutable
data class TelekinTokens(
    val canvas: Color,
    val surface: Color,
    val elevated: Color,
    val textPrimary: Color,
    val textSecondary: Color,
    val borderSubtle: Color,
    val accentPrimary: Color,
    val statusOk: Color,
    val statusWarn: Color,
    val statusDanger: Color,
    val accentForeground: Color,
    val mediaStageBg: Color,
    val shadowTint: Color,
    val scrimBackdrop: Color,
    val isDark: Boolean,
)

val DarkTelekinTokens = TelekinTokens(
    canvas = Color(0xFF0A0A0A),
    surface = Color(0xFF0F0E0D),
    elevated = Color(0xFF1A1816),
    textPrimary = Color(0xFFFCFBF9),
    textSecondary = Color(0xFFB8B1A6),
    borderSubtle = Color(0xFFFCFBF9),
    accentPrimary = Color(0xFF1E90FF),
    statusOk = Color(0xFF1E90FF),
    statusWarn = Color(0xFFFCFBF9),
    statusDanger = Color(0xFFFCFBF9),
    accentForeground = Color(0xFF0A0A0A),
    mediaStageBg = Color(0xFF050505),
    shadowTint = Color(0x00000000),
    scrimBackdrop = Color(0xCC000000),
    isDark = true,
)

val LightTelekinTokens = TelekinTokens(
    canvas = Color(0xFFFCFBF9),
    surface = Color(0xFFFCFBF9),
    elevated = Color(0xFFF4F1EA),
    textPrimary = Color(0xFF0A0A0A),
    textSecondary = Color(0xFF6B655C),
    borderSubtle = Color(0xFF0A0A0A),
    accentPrimary = Color(0xFF1E90FF),
    statusOk = Color(0xFF1E90FF),
    statusWarn = Color(0xFF0A0A0A),
    statusDanger = Color(0xFF0A0A0A),
    accentForeground = Color(0xFF0A0A0A),
    mediaStageBg = Color(0xFF0C0C0C),
    shadowTint = Color(0x00000000),
    scrimBackdrop = Color(0xB30A0A0A),
    isDark = false,
)

val DarkColorScheme = darkColorScheme(
    primary = DarkTelekinTokens.accentPrimary,
    onPrimary = DarkTelekinTokens.accentForeground,
    primaryContainer = Color(0xFF1A1816),
    onPrimaryContainer = Color(0xFFFCFBF9),
    secondary = DarkTelekinTokens.textPrimary,
    onSecondary = Color(0xFF0A0A0A),
    secondaryContainer = DarkTelekinTokens.elevated,
    onSecondaryContainer = DarkTelekinTokens.textPrimary,
    tertiary = DarkTelekinTokens.accentPrimary,
    onTertiary = Color(0xFF0A0A0A),
    background = DarkTelekinTokens.canvas,
    onBackground = DarkTelekinTokens.textPrimary,
    surface = DarkTelekinTokens.surface,
    onSurface = DarkTelekinTokens.textPrimary,
    surfaceVariant = DarkTelekinTokens.elevated,
    onSurfaceVariant = DarkTelekinTokens.textSecondary,
    surfaceContainerLowest = DarkTelekinTokens.canvas,
    surfaceContainerLow = DarkTelekinTokens.surface,
    surfaceContainer = DarkTelekinTokens.surface,
    surfaceContainerHigh = DarkTelekinTokens.elevated,
    surfaceContainerHighest = DarkTelekinTokens.elevated,
    outline = DarkTelekinTokens.borderSubtle,
    outlineVariant = DarkTelekinTokens.borderSubtle,
    error = DarkTelekinTokens.textPrimary,
    onError = Color(0xFF0A0A0A),
    errorContainer = Color(0xFF1A1816),
    onErrorContainer = Color(0xFFFCFBF9),
    scrim = DarkTelekinTokens.scrimBackdrop,
)

val LightColorScheme = lightColorScheme(
    primary = LightTelekinTokens.accentPrimary,
    onPrimary = LightTelekinTokens.accentForeground,
    primaryContainer = Color(0xFFE8F3FF),
    onPrimaryContainer = Color(0xFF0A0A0A),
    secondary = LightTelekinTokens.textPrimary,
    onSecondary = LightTelekinTokens.surface,
    secondaryContainer = LightTelekinTokens.elevated,
    onSecondaryContainer = LightTelekinTokens.textPrimary,
    tertiary = LightTelekinTokens.accentPrimary,
    onTertiary = Color(0xFF0A0A0A),
    background = LightTelekinTokens.canvas,
    onBackground = LightTelekinTokens.textPrimary,
    surface = LightTelekinTokens.surface,
    onSurface = LightTelekinTokens.textPrimary,
    surfaceVariant = LightTelekinTokens.elevated,
    onSurfaceVariant = LightTelekinTokens.textSecondary,
    surfaceContainerLowest = LightTelekinTokens.surface,
    surfaceContainerLow = LightTelekinTokens.canvas,
    surfaceContainer = LightTelekinTokens.surface,
    surfaceContainerHigh = LightTelekinTokens.elevated,
    surfaceContainerHighest = LightTelekinTokens.elevated,
    outline = LightTelekinTokens.borderSubtle,
    outlineVariant = LightTelekinTokens.borderSubtle,
    error = LightTelekinTokens.textPrimary,
    onError = LightTelekinTokens.surface,
    errorContainer = Color(0xFFF4F1EA),
    onErrorContainer = Color(0xFF0A0A0A),
    scrim = LightTelekinTokens.scrimBackdrop,
)

private val HandTitleFamily = FontFamily.Cursive

val TelekinTypography = Typography(
    displayLarge = TextStyle(
        fontFamily = HandTitleFamily,
        fontWeight = FontWeight.Bold,
        fontSize = 40.sp,
        lineHeight = 46.sp,
        letterSpacing = 0.sp,
    ),
    headlineMedium = TextStyle(
        fontFamily = HandTitleFamily,
        fontWeight = FontWeight.Bold,
        fontSize = 30.sp,
        lineHeight = 36.sp,
        letterSpacing = 0.sp,
    ),
    headlineSmall = TextStyle(
        fontFamily = HandTitleFamily,
        fontWeight = FontWeight.Bold,
        fontSize = 25.sp,
        lineHeight = 31.sp,
        letterSpacing = 0.sp,
    ),
    titleLarge = TextStyle(
        fontWeight = FontWeight.Bold,
        fontSize = 20.sp,
        lineHeight = 26.sp,
        letterSpacing = 0.sp,
    ),
    titleMedium = TextStyle(
        fontWeight = FontWeight.Bold,
        fontSize = 16.sp,
        lineHeight = 22.sp,
    ),
    bodyLarge = TextStyle(
        fontWeight = FontWeight.Normal,
        fontSize = 15.sp,
        lineHeight = 23.sp,
    ),
    bodyMedium = TextStyle(
        fontWeight = FontWeight.Normal,
        fontSize = 13.5.sp,
        lineHeight = 20.sp,
    ),
    bodySmall = TextStyle(
        fontWeight = FontWeight.Normal,
        fontSize = 12.sp,
        lineHeight = 18.sp,
    ),
    labelLarge = TextStyle(
        fontWeight = FontWeight.SemiBold,
        fontSize = 14.sp,
        lineHeight = 19.sp,
    ),
    labelMedium = TextStyle(
        fontWeight = FontWeight.SemiBold,
        fontSize = 12.5.sp,
        lineHeight = 17.sp,
    ),
    labelSmall = TextStyle(
        fontWeight = FontWeight.Medium,
        fontSize = 11.sp,
        lineHeight = 15.sp,
    ),
)

val TelekinShapes = Shapes(
    small = RoundedCornerShape(topStart = 10.dp, topEnd = 6.dp, bottomEnd = 11.dp, bottomStart = 7.dp),
    medium = RoundedCornerShape(topStart = 16.dp, topEnd = 10.dp, bottomEnd = 18.dp, bottomStart = 12.dp),
    large = RoundedCornerShape(topStart = 22.dp, topEnd = 14.dp, bottomEnd = 24.dp, bottomStart = 16.dp),
    extraLarge = RoundedCornerShape(topStart = 28.dp, topEnd = 18.dp, bottomEnd = 30.dp, bottomStart = 20.dp),
)

val LocalTelekinTokens = staticCompositionLocalOf { LightTelekinTokens }

object TelekinTheme {
    val tokens: TelekinTokens
        @Composable
        @ReadOnlyComposable
        get() = LocalTelekinTokens.current
}

@Composable
fun TelekinTheme(
    darkTheme: Boolean = false,
    content: @Composable () -> Unit,
) {
    val tokens = if (darkTheme) DarkTelekinTokens else LightTelekinTokens
    val colorScheme = if (darkTheme) DarkColorScheme else LightColorScheme

    CompositionLocalProvider(LocalTelekinTokens provides tokens) {
        MaterialTheme(
            colorScheme = colorScheme,
            typography = TelekinTypography,
            shapes = TelekinShapes,
            content = content,
        )
    }
}
