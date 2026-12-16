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
 * Semantic color tokens mapped 1:1 from `apps/web/src/theme/themeStore.ts`.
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
    canvas = Color(0xFF0C1118),
    surface = Color(0xFF131B26),
    elevated = Color(0xFF1B2636),
    textPrimary = Color(0xFFE6EDF7),
    textSecondary = Color(0xFF94A3B8),
    borderSubtle = Color(0xFF263449),
    accentPrimary = Color(0xFF38BDF8),
    statusOk = Color(0xFF22C55E),
    statusWarn = Color(0xFFF59E0B),
    statusDanger = Color(0xFFF87171),
    accentForeground = Color(0xFF09101D),
    mediaStageBg = Color(0xFF05070B),
    shadowTint = Color(0x57000000),
    scrimBackdrop = Color(0x8F000000),
    isDark = true,
)

val LightTelekinTokens = TelekinTokens(
    canvas = Color(0xFFF3F5F8),
    surface = Color(0xFFFFFFFF),
    elevated = Color(0xFFE9EEF5),
    textPrimary = Color(0xFF0F172A),
    textSecondary = Color(0xFF475569),
    borderSubtle = Color(0xFFD5DDE8),
    accentPrimary = Color(0xFF1D4ED8),
    statusOk = Color(0xFF0F9D58),
    statusWarn = Color(0xFFD97706),
    statusDanger = Color(0xFFDC2626),
    accentForeground = Color(0xFFFFFFFF),
    mediaStageBg = Color(0xFF0B1019),
    shadowTint = Color(0x240F172A),
    scrimBackdrop = Color(0x610F172A),
    isDark = false,
)

val DarkColorScheme = darkColorScheme(
    primary = DarkTelekinTokens.accentPrimary,
    onPrimary = DarkTelekinTokens.accentForeground,
    primaryContainer = Color(0xFF0C4A6E),
    onPrimaryContainer = Color(0xFFE0F2FE),
    secondary = DarkTelekinTokens.statusOk,
    onSecondary = Color(0xFF052E16),
    secondaryContainer = DarkTelekinTokens.elevated,
    onSecondaryContainer = DarkTelekinTokens.textPrimary,
    tertiary = DarkTelekinTokens.statusWarn,
    onTertiary = Color(0xFF2B1700),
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
    surfaceContainerHighest = Color(0xFF233145),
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
    primaryContainer = Color(0xFFDBEAFE),
    onPrimaryContainer = Color(0xFF1E3A8A),
    secondary = LightTelekinTokens.statusOk,
    onSecondary = Color(0xFFFFFFFF),
    secondaryContainer = LightTelekinTokens.elevated,
    onSecondaryContainer = LightTelekinTokens.textPrimary,
    tertiary = LightTelekinTokens.statusWarn,
    onTertiary = Color(0xFFFFFFFF),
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
    surfaceContainerHighest = Color(0xFFDDE5F0),
    outline = LightTelekinTokens.borderSubtle,
    outlineVariant = LightTelekinTokens.borderSubtle,
    error = LightTelekinTokens.statusDanger,
    onError = Color(0xFFFFFFFF),
    errorContainer = Color(0xFFFEE2E2),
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

val LocalTelekinTokens = staticCompositionLocalOf { DarkTelekinTokens }

object TelekinTheme {
    val tokens: TelekinTokens
        @Composable
        @ReadOnlyComposable
        get() = LocalTelekinTokens.current
}

@Composable
fun TelekinTheme(
    darkTheme: Boolean = true,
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
