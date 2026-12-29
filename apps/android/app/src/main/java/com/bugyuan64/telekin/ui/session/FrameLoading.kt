package com.bugyuan64.telekin.ui.session

import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.bugyuan64.telekin.ui.theme.inkSurface

/**
 * 画面首帧加载动效：手绘旋转弧线 + 脉冲圆点，竖屏主页面与横屏全屏页共用。
 * 画面出现前键鼠输入由上层禁用，此组件只负责清晰的“正在加载画面”反馈。
 */
@Composable
fun FrameLoadingOverlay(
    modifier: Modifier = Modifier,
    compact: Boolean = false,
    showCard: Boolean = true,
    darkBackground: Boolean = false,
    detail: String? = null,
) {
    val tokens = TelekinTheme.tokens
    val primaryText = if (darkBackground) Color(0xFFFCFBF9) else tokens.textPrimary
    val secondaryText = if (darkBackground) Color(0xFFB8B1A6) else tokens.textSecondary
    val spinnerColor = if (darkBackground) Color(0xFFFCFBF9) else tokens.accentPrimary
    val content = @Composable {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            HandLoadingSpinner(
                size = if (compact) 26.dp else 38.dp,
                color = spinnerColor,
                trackColor = if (darkBackground) Color(0xFFFCFBF9).copy(alpha = 0.2f) else tokens.textPrimary.copy(alpha = 0.14f),
            )
            Spacer(modifier = Modifier.height(if (compact) 7.dp else 12.dp))
            Text(
                text = "正在加载画面",
                style = if (compact) MaterialTheme.typography.titleSmall else MaterialTheme.typography.headlineSmall,
                fontWeight = FontWeight.Bold,
                color = primaryText,
                textAlign = TextAlign.Center,
            )
            if (!compact) {
                Spacer(modifier = Modifier.height(4.dp))
                Text(
                    text = "画面出现前键鼠操作已暂时禁用",
                    style = MaterialTheme.typography.bodySmall,
                    color = secondaryText,
                    textAlign = TextAlign.Center,
                )
            }
            if (!detail.isNullOrBlank()) {
                Spacer(modifier = Modifier.height(if (compact) 3.dp else 8.dp))
                Text(
                    text = detail,
                    style = MaterialTheme.typography.labelSmall,
                    color = secondaryText,
                    textAlign = TextAlign.Center,
                )
            }
            Spacer(modifier = Modifier.height(if (compact) 6.dp else 10.dp))
            LoadingDots(
                color = tokens.accentPrimary,
                dotSize = if (compact) 5.dp else 7.dp,
            )
        }
    }

    if (showCard) {
        Box(
            modifier = modifier
                .inkSurface(
                    fill = tokens.surface,
                    borderColor = tokens.textPrimary,
                    borderWidth = 2.6.dp,
                    radius = 24.dp,
                    seed = 77,
                )
                .padding(horizontal = 28.dp, vertical = 24.dp),
            contentAlignment = Alignment.Center,
        ) {
            content()
        }
    } else {
        Box(modifier = modifier, contentAlignment = Alignment.Center) {
            content()
        }
    }
}

/** 手绘旋转加载弧线：首帧遮罩、连接状态卡与启动闪屏共用。 */
@Composable
internal fun HandLoadingSpinner(
    size: Dp,
    modifier: Modifier = Modifier,
    color: Color = TelekinTheme.tokens.accentPrimary,
    trackColor: Color = TelekinTheme.tokens.textPrimary.copy(alpha = 0.16f),
) {
    val transition = rememberInfiniteTransition(label = "frame-loading-spinner")
    val angle by transition.animateFloat(
        initialValue = 0f,
        targetValue = 360f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1050, easing = LinearEasing),
            repeatMode = RepeatMode.Restart,
        ),
        label = "frame-loading-angle",
    )
    Canvas(modifier = modifier.size(size)) {
        val stroke = Stroke(width = (size.toPx() * 0.085f).coerceIn(2.2.dp.toPx(), 3.4.dp.toPx()), cap = StrokeCap.Round)
        drawCircle(color = trackColor, style = stroke)
        rotate(degrees = angle) {
            drawArc(
                color = color,
                startAngle = -80f,
                sweepAngle = 220f,
                useCenter = false,
                style = stroke,
            )
        }
    }
}

@Composable
private fun LoadingDots(
    color: Color,
    dotSize: Dp,
) {
    val transition = rememberInfiniteTransition(label = "frame-loading-dots")
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        for (index in 0..2) {
            val alpha by transition.animateFloat(
                initialValue = 0.25f,
                targetValue = 1f,
                animationSpec = infiniteRepeatable(
                    animation = tween(durationMillis = 520, delayMillis = index * 150, easing = FastOutSlowInEasing),
                    repeatMode = RepeatMode.Reverse,
                ),
                label = "frame-loading-dot-$index",
            )
            Box(
                modifier = Modifier
                    .size(dotSize)
                    .graphicsLayer { this.alpha = alpha }
                    .background(color, androidx.compose.foundation.shape.CircleShape),
            )
        }
    }
}
