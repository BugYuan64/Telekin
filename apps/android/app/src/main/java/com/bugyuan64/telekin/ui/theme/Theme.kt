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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * Semantic color tokens for the Android control UI（暖白/墨黑极简主题，与 Windows 端一致）。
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
    canvas = Color(0xFF141311),
    surface = Color(0xFF1C1A17),
    elevated = Color(0xFF26231F),
    textPrimary = Color(0xFFF2EFE8),
    textSecondary = Color(0xFFA29B90),
    borderSubtle = Color(0xFF322E29),
    accentPrimary = Color(0xFFF2EFE8),
    statusOk = Color(0xFF4CD38A),
    statusWarn = Color(0xFFF0B63A),
    statusDanger = Color(0xFFF07A73),
    accentForeground = Color(0xFF141311),
    mediaStageBg = Color(0xFF0A0908),
    shadowTint = Color(0x66000000),
    scrimBackdrop = Color(0xA6141311),
    isDark = true,
)

val LightTelekinTokens = TelekinTokens(
    canvas = Color(0xFFF2EFE8),
    surface = Color(0xFFFBFAF6),
    elevated = Color(0xFFF5F2EB),
    textPrimary = Color(0xFF141311),
    textSecondary = Color(0xFF827C72),
    borderSubtle = Color(0xFFE5E0D6),
    accentPrimary = Color(0xFF141311),
    statusOk = Color(0xFF2FBF71),
    statusWarn = Color(0xFFE5A00D),
    statusDanger = Color(0xFFD54B45),
    accentForeground = Color(0xFFFBFAF6),
    mediaStageBg = Color(0xFF0B0A09),
    shadowTint = Color(0x262A2316),
    scrimBackdrop = Color(0x99141311),
    isDark = false,
)

val DarkColorScheme = darkColorScheme(
    primary = DarkTelekinTokens.accentPrimary,
    onPrimary = DarkTelekinTokens.accentForeground,
    primaryContainer = Color(0xFF322E29),
    onPrimaryContainer = Color(0xFFF2EFE8),
    secondary = DarkTelekinTokens.statusOk,
    onSecondary = Color(0xFF0A2A18),
    secondaryContainer = DarkTelekinTokens.elevated,
    onSecondaryContainer = DarkTelekinTokens.textPrimary,
    tertiary = DarkTelekinTokens.statusWarn,
    onTertiary = Color(0xFF2A1C00),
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
    surfaceContainerHighest = Color(0xFF322E29),
    outline = DarkTelekinTokens.borderSubtle,
    outlineVariant = DarkTelekinTokens.borderSubtle,
    error = DarkTelekinTokens.statusDanger,
    onError = Color(0xFF2A0606),
    errorContainer = Color(0xFF451A1A),
    onErrorContainer = Color(0xFFFEE2E2),
    scrim = DarkTelekinTokens.scrimBackdrop,
)

val LightColorScheme = lightColorScheme(
    primary = LightTelekinTokens.accentPrimary,
    onPrimary = LightTelekinTokens.accentForeground,
    primaryContainer = Color(0xFFE9E4DA),
    onPrimaryContainer = Color(0xFF141311),
    secondary = LightTelekinTokens.statusOk,
    onSecondary = Color(0xFFFBFAF6),
    secondaryContainer = LightTelekinTokens.elevated,
    onSecondaryContainer = LightTelekinTokens.textPrimary,
    tertiary = LightTelekinTokens.statusWarn,
    onTertiary = Color(0xFFFBFAF6),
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
    surfaceContainerHighest = Color(0xFFE9E4DA),
    outline = LightTelekinTokens.borderSubtle,
    outlineVariant = LightTelekinTokens.borderSubtle,
    error = LightTelekinTokens.statusDanger,
    onError = Color(0xFFFBFAF6),
    errorContainer = Color(0xFFFBE3E1),
    onErrorContainer = Color(0xFF7F1D1D),
    scrim = LightTelekinTokens.scrimBackdrop,
)

val TelekinTypography = Typography(
    headlineMedium = TextStyle(
        fontWeight = FontWeight.SemiBold,
        fontSize = 24.sp,
        lineHeight = 32.sp,
        letterSpacing = (-0.2).sp,
    ),
    titleLarge = TextStyle(
        fontWeight = FontWeight.SemiBold,
        fontSize = 19.sp,
        lineHeight = 26.sp,
    ),
    titleMedium = TextStyle(
        fontWeight = FontWeight.SemiBold,
        fontSize = 15.sp,
        lineHeight = 22.sp,
    ),
    bodyLarge = TextStyle(
        fontWeight = FontWeight.Normal,
        fontSize = 15.sp,
        lineHeight = 22.sp,
    ),
    bodyMedium = TextStyle(
        fontWeight = FontWeight.Normal,
        fontSize = 13.sp,
        lineHeight = 19.sp,
    ),
    labelLarge = TextStyle(
        fontWeight = FontWeight.Medium,
        fontSize = 13.sp,
        lineHeight = 18.sp,
    ),
    labelSmall = TextStyle(
        fontWeight = FontWeight.Medium,
        fontSize = 11.sp,
        lineHeight = 14.sp,
    ),
)

val TelekinShapes = Shapes(
    small = RoundedCornerShape(8.dp),
    medium = RoundedCornerShape(12.dp),
    large = RoundedCornerShape(16.dp),
    extraLarge = RoundedCornerShape(24.dp),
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
