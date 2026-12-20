package com.bugyuan64.telekin.ui.pairing

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Handler
import android.os.Looper
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.Camera
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.FlashOff
import androidx.compose.material.icons.rounded.FlashOn
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.data.BoundHostInfo
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.google.zxing.BinaryBitmap
import com.google.zxing.LuminanceSource
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

private val ScannerStageBg = Color(0xFF0B0A09)
private val ScannerScrim = Color(0xA6141311)
private val ScannerFrameColor = Color(0xFFFBFAF6)
private const val QR_ROI_FRACTION = 0.68f

/**
 * 扫码绑定页：CameraX 取景 + 暖白/墨黑极简遮罩 + 矩形二维码锁定框与扫描动效，
 * ZXing 离线识别电脑端二维码；识别后调用 `coreBridge.pairWithQr`，等待 Windows 端确认绑定。
 */
@Composable
fun PairingScreen(
    coreBridge: CoreBridge,
    onPaired: (BoundHostInfo) -> Unit,
    onCancel: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val scope = rememberCoroutineScope()
    val haptic = LocalHapticFeedback.current
    val mainHandler = remember { Handler(Looper.getMainLooper()) }

    var hasPermission by remember {
        mutableStateOf(
            ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                PackageManager.PERMISSION_GRANTED,
        )
    }
    var permissionRequested by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var errorText by remember { mutableStateOf<String?>(null) }
    var camera by remember { mutableStateOf<Camera?>(null) }
    var hasFlash by remember { mutableStateOf(false) }
    var torchOn by remember { mutableStateOf(false) }

    val handled = remember { AtomicBoolean(false) }
    val busyFlag = remember { AtomicBoolean(false) }
    val analysisExecutor = remember { Executors.newSingleThreadExecutor() }
    val previewView = remember {
        PreviewView(context).apply {
            implementationMode = PreviewView.ImplementationMode.COMPATIBLE
            scaleType = PreviewView.ScaleType.FILL_CENTER
        }
    }
    var cameraProvider by remember { mutableStateOf<ProcessCameraProvider?>(null) }

    val permissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        hasPermission = granted
        permissionRequested = true
    }

    LaunchedEffect(Unit) {
        if (!hasPermission && !permissionRequested) {
            permissionLauncher.launch(Manifest.permission.CAMERA)
        }
    }

    fun handleQr(raw: String) {
        if (!raw.startsWith("telekin://pair")) return
        if (busyFlag.get() || !handled.compareAndSet(false, true)) return
        busyFlag.set(true)
        busy = true
        errorText = null
        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
        scope.launch {
            val result = coreBridge.pairWithQr(raw)
            result.onSuccess { binding ->
                onPaired(binding)
            }.onFailure { err ->
                busy = false
                busyFlag.set(false)
                handled.set(false)
                errorText = err.message ?: "配对失败，请刷新电脑端二维码后重试"
            }
        }
    }

    LaunchedEffect(hasPermission, lifecycleOwner) {
        if (!hasPermission) return@LaunchedEffect
        try {
            val provider = awaitCameraProvider(context)
            cameraProvider = provider
            val preview = Preview.Builder().build().also {
                it.setSurfaceProvider(previewView.surfaceProvider)
            }
            val analysis = ImageAnalysis.Builder()
                .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                .build()
            val analyzer = QrCodeAnalyzer(
                paused = { handled.get() || busyFlag.get() },
                onDecoded = { text -> mainHandler.post { handleQr(text) } },
            )
            analysis.setAnalyzer(analysisExecutor, analyzer)
            provider.unbindAll()
            val boundCamera = provider.bindToLifecycle(
                lifecycleOwner,
                CameraSelector.DEFAULT_BACK_CAMERA,
                preview,
                analysis,
            )
            camera = boundCamera
            hasFlash = runCatching { boundCamera.cameraInfo.hasFlashUnit() }.getOrDefault(false)
        } catch (err: Throwable) {
            errorText = "无法启动相机: ${err.message ?: "未知错误"}"
        }
    }

    DisposableEffect(Unit) {
        onDispose {
            handled.set(true)
            runCatching { cameraProvider?.unbindAll() }
            runCatching { analysisExecutor.shutdown() }
        }
    }

    val infiniteTransition = rememberInfiniteTransition(label = "qr-scanner")
    val scanProgress by infiniteTransition.animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1900, easing = LinearEasing),
            repeatMode = RepeatMode.Restart,
        ),
        label = "scan-beam",
    )
    val pulseAlpha by infiniteTransition.animateFloat(
        initialValue = 0.35f,
        targetValue = 0.9f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1100, easing = FastOutSlowInEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "frame-pulse",
    )

    if (!hasPermission) {
        Box(
            modifier = modifier
                .fillMaxSize()
                .background(tokens.canvas),
        ) {
            IconButton(
                onClick = onCancel,
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .statusBarsPadding()
                    .padding(12.dp),
            ) {
                Icon(Icons.Rounded.Close, contentDescription = "取消扫码", tint = tokens.textPrimary)
            }
            Column(
                modifier = Modifier
                    .align(Alignment.Center)
                    .padding(28.dp),
                verticalArrangement = Arrangement.Center,
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Surface(
                    shape = RoundedCornerShape(22.dp),
                    color = tokens.surface,
                    border = BorderStroke(1.dp, tokens.borderSubtle),
                ) {
                    Column(
                        modifier = Modifier.padding(horizontal = 24.dp, vertical = 24.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.QrCodeScanner,
                            contentDescription = null,
                            tint = tokens.textPrimary,
                            modifier = Modifier.size(40.dp),
                        )
                        Spacer(modifier = Modifier.height(12.dp))
                        Text(
                            text = "需要相机权限才能扫描电脑二维码",
                            style = MaterialTheme.typography.titleMedium,
                            color = tokens.textPrimary,
                            textAlign = TextAlign.Center,
                        )
                        Spacer(modifier = Modifier.height(6.dp))
                        Text(
                            text = "Telekin 仅使用相机识别电脑端绑定码，不会上传或保存画面。",
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.textSecondary,
                            textAlign = TextAlign.Center,
                        )
                        Spacer(modifier = Modifier.height(16.dp))
                        Button(
                            onClick = { permissionLauncher.launch(Manifest.permission.CAMERA) },
                            shape = RoundedCornerShape(999.dp),
                            colors = ButtonDefaults.buttonColors(
                                containerColor = tokens.accentPrimary,
                                contentColor = tokens.accentForeground,
                            ),
                        ) { Text("授予相机权限") }
                    }
                }
            }
        }
        return
    }

    val activeColor = when {
        busy -> tokens.statusOk
        errorText != null -> tokens.statusDanger
        else -> ScannerFrameColor
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(ScannerStageBg),
    ) {
        AndroidView(
            modifier = Modifier.fillMaxSize(),
            factory = { previewView },
        )

        QrScannerOverlay(
            activeColor = activeColor,
            showBeam = !busy && errorText == null,
            scanProgress = scanProgress,
            pulseAlpha = pulseAlpha,
        )

        // 顶部暖白/墨黑悬浮栏
        Surface(
            modifier = Modifier
                .align(Alignment.TopCenter)
                .statusBarsPadding()
                .padding(horizontal = 16.dp, vertical = 10.dp)
                .fillMaxWidth(),
            shape = RoundedCornerShape(22.dp),
            color = tokens.surface.copy(alpha = 0.94f),
            border = BorderStroke(1.dp, tokens.borderSubtle.copy(alpha = 0.72f)),
            shadowElevation = 10.dp,
        ) {
            Row(
                modifier = Modifier.padding(horizontal = 6.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                IconButton(onClick = onCancel) {
                    Icon(
                        imageVector = Icons.Rounded.Close,
                        contentDescription = "取消扫码",
                        tint = tokens.textPrimary,
                    )
                }
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "扫描电脑上的二维码",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                        color = tokens.textPrimary,
                    )
                    Text(
                        text = "Telekin 设备绑定",
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.textSecondary,
                    )
                }
                if (hasFlash) {
                    IconButton(
                        onClick = {
                            val next = !torchOn
                            torchOn = next
                            runCatching { camera?.cameraControl?.enableTorch(next) }
                        },
                    ) {
                        Icon(
                            imageVector = if (torchOn) Icons.Rounded.FlashOn else Icons.Rounded.FlashOff,
                            contentDescription = if (torchOn) "关闭闪光灯" else "打开闪光灯",
                            tint = if (torchOn) tokens.statusWarn else tokens.textSecondary,
                        )
                    }
                } else {
                    Spacer(modifier = Modifier.size(48.dp))
                }
            }
        }

        // 识别成功、等待电脑确认时的中央反馈
        if (busy) {
            Surface(
                modifier = Modifier.align(Alignment.Center),
                shape = RoundedCornerShape(20.dp),
                color = tokens.surface.copy(alpha = 0.96f),
                border = BorderStroke(1.dp, tokens.statusOk.copy(alpha = 0.45f)),
                shadowElevation = 12.dp,
            ) {
                Column(
                    modifier = Modifier.padding(horizontal = 22.dp, vertical = 18.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(28.dp),
                        strokeWidth = 3.dp,
                        color = tokens.statusOk,
                    )
                    Spacer(modifier = Modifier.height(10.dp))
                    Text(
                        text = "识别成功",
                        style = MaterialTheme.typography.titleMedium,
                        color = tokens.textPrimary,
                    )
                    Spacer(modifier = Modifier.height(2.dp))
                    Text(
                        text = "等待电脑端确认…",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.textSecondary,
                    )
                }
            }
        }

        // 底部状态/错误提示卡
        Surface(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .navigationBarsPadding()
                .padding(horizontal = 16.dp, vertical = 18.dp)
                .fillMaxWidth(),
            shape = RoundedCornerShape(22.dp),
            color = tokens.surface.copy(alpha = 0.95f),
            border = BorderStroke(
                1.dp,
                if (errorText != null) tokens.statusDanger.copy(alpha = 0.4f) else tokens.borderSubtle,
            ),
            shadowElevation = 10.dp,
        ) {
            Column(modifier = Modifier.padding(horizontal = 18.dp, vertical = 15.dp)) {
                when {
                    busy -> Row(verticalAlignment = Alignment.CenterVertically) {
                        Box(
                            modifier = Modifier
                                .size(9.dp)
                                .background(tokens.statusOk.copy(alpha = 0.9f), CircleShape),
                        )
                        Spacer(modifier = Modifier.width(10.dp))
                        Column {
                            Text(
                                text = "已识别电脑端二维码",
                                style = MaterialTheme.typography.titleMedium,
                                color = tokens.textPrimary,
                            )
                            Spacer(modifier = Modifier.height(2.dp))
                            Text(
                                text = "请在电脑弹窗中点击「允许本次」或「始终信任」完成绑定",
                                style = MaterialTheme.typography.bodySmall,
                                color = tokens.textSecondary,
                            )
                        }
                    }

                    errorText != null -> Column {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Icon(
                                imageVector = Icons.Rounded.ErrorOutline,
                                contentDescription = null,
                                tint = tokens.statusDanger,
                                modifier = Modifier.size(20.dp),
                            )
                            Spacer(modifier = Modifier.width(8.dp))
                            Text(
                                text = "配对未完成",
                                style = MaterialTheme.typography.titleMedium,
                                color = tokens.statusDanger,
                            )
                        }
                        Spacer(modifier = Modifier.height(6.dp))
                        Text(
                            text = errorText.orEmpty(),
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.textSecondary,
                        )
                        Spacer(modifier = Modifier.height(12.dp))
                        Button(
                            onClick = {
                                errorText = null
                                busy = false
                                busyFlag.set(false)
                                handled.set(false)
                            },
                            shape = RoundedCornerShape(999.dp),
                            colors = ButtonDefaults.buttonColors(
                                containerColor = tokens.accentPrimary,
                                contentColor = tokens.accentForeground,
                            ),
                        ) { Text("重新扫描") }
                    }

                    else -> Row(verticalAlignment = Alignment.CenterVertically) {
                        Box(
                            modifier = Modifier
                                .size(9.dp)
                                .background(tokens.statusOk.copy(alpha = 0.85f + 0.15f * pulseAlpha), CircleShape),
                        )
                        Spacer(modifier = Modifier.width(10.dp))
                        Column {
                            Text(
                                text = "将电脑上的二维码放入取景框内",
                                style = MaterialTheme.typography.titleMedium,
                                color = tokens.textPrimary,
                            )
                            Spacer(modifier = Modifier.height(2.dp))
                            Text(
                                text = "识别后请在电脑上确认；二维码会自动识别，无需按快门",
                                style = MaterialTheme.typography.bodySmall,
                                color = tokens.textSecondary,
                            )
                        }
                    }
                }
            }
        }
    }
}

/** 全屏遮罩 + 矩形二维码锁定框（四角高亮括号、圆角边框、扫描光束与脉冲描边）。 */
@Composable
private fun QrScannerOverlay(
    activeColor: Color,
    showBeam: Boolean,
    scanProgress: Float,
    pulseAlpha: Float,
) {
    Canvas(modifier = Modifier.fillMaxSize()) {
        val side = minOf(size.minDimension * QR_ROI_FRACTION, 300.dp.toPx())
        val left = (size.width - side) / 2f
        val top = (size.height - side) / 2f
        val radius = 22.dp.toPx()
        val corner = CornerRadius(radius, radius)
        val frame = Rect(left, top, left + side, top + side)

        // 外围压暗遮罩，中间挖出矩形取景窗口。
        val scrim = Path().apply {
            fillType = PathFillType.EvenOdd
            addRect(Rect(0f, 0f, size.width, size.height))
            addRoundRect(RoundRect(left, top, left + side, top + side, corner))
        }
        drawPath(scrim, color = ScannerScrim)

        // 取景框细边与呼吸外发光。
        drawRoundRect(
            color = activeColor.copy(alpha = 0.16f + 0.16f * pulseAlpha),
            topLeft = frame.topLeft,
            size = frame.size,
            cornerRadius = corner,
            style = Stroke(width = 6.dp.toPx()),
        )
        drawRoundRect(
            color = ScannerFrameColor.copy(alpha = 0.42f),
            topLeft = frame.topLeft,
            size = frame.size,
            cornerRadius = corner,
            style = Stroke(width = 1.5.dp.toPx()),
        )

        // 四角矩形锁定括号（沿圆角边缘描弧 + 直边延伸）。
        val bracket = 24.dp.toPx()
        val strokeWidth = 4.dp.toPx()
        val arcSize = Size(radius * 2f, radius * 2f)
        val bracketStyle = Stroke(width = strokeWidth, cap = StrokeCap.Round)
        fun segment(start: Offset, end: Offset) {
            drawLine(
                color = activeColor,
                start = start,
                end = end,
                strokeWidth = strokeWidth,
                cap = StrokeCap.Round,
            )
        }
        // 左上
        drawArc(activeColor, 180f, 90f, false, Offset(left, top), arcSize, style = bracketStyle)
        segment(Offset(left, top + radius), Offset(left, top + radius + bracket))
        segment(Offset(left + radius, top), Offset(left + radius + bracket, top))
        // 右上
        drawArc(activeColor, 270f, 90f, false, Offset(left + side - radius * 2f, top), arcSize, style = bracketStyle)
        segment(Offset(left + side, top + radius), Offset(left + side, top + radius + bracket))
        segment(Offset(left + side - radius, top), Offset(left + side - radius - bracket, top))
        // 右下
        drawArc(activeColor, 0f, 90f, false, Offset(left + side - radius * 2f, top + side - radius * 2f), arcSize, style = bracketStyle)
        segment(Offset(left + side, top + side - radius), Offset(left + side, top + side - radius - bracket))
        segment(Offset(left + side - radius, top + side), Offset(left + side - radius - bracket, top + side))
        // 左下
        drawArc(activeColor, 90f, 90f, false, Offset(left, top + side - radius * 2f), arcSize, style = bracketStyle)
        segment(Offset(left, top + side - radius), Offset(left, top + side - radius - bracket))
        segment(Offset(left + radius, top + side), Offset(left + radius + bracket, top + side))

        if (showBeam) {
            val clip = Path().apply {
                addRoundRect(RoundRect(left, top, left + side, top + side, corner))
            }
            clipPath(clip) {
                val travel = side - 28.dp.toPx()
                val beamY = top + 14.dp.toPx() + travel * scanProgress
                val glowHeight = 56.dp.toPx()
                drawRect(
                    brush = Brush.verticalGradient(
                        colors = listOf(Color.Transparent, activeColor.copy(alpha = 0.20f)),
                        startY = beamY - glowHeight,
                        endY = beamY,
                    ),
                    topLeft = Offset(left, beamY - glowHeight),
                    size = Size(side, glowHeight),
                )
                drawLine(
                    color = activeColor.copy(alpha = 0.95f),
                    start = Offset(left + 12.dp.toPx(), beamY),
                    end = Offset(left + side - 12.dp.toPx(), beamY),
                    strokeWidth = 2.dp.toPx(),
                    cap = StrokeCap.Round,
                )
            }
        }
    }
}

private suspend fun awaitCameraProvider(context: Context): ProcessCameraProvider =
    suspendCancellableCoroutine { continuation ->
        val future = ProcessCameraProvider.getInstance(context)
        future.addListener(
            {
                if (!continuation.isActive) return@addListener
                runCatching { future.get() }
                    .onSuccess { continuation.resume(it) }
                    .onFailure { continuation.resumeWithException(it) }
            },
            ContextCompat.getMainExecutor(context),
        )
    }

/**
 * 只分析屏幕中央与取景框对应的方形 ROI（60fps 预览下也能低延迟识别），
 * 支持任意方向二维码；配对失败后 `paused` 解除即可继续扫描，不再永久停止。
 */
private class QrCodeAnalyzer(
    private val paused: () -> Boolean,
    private val onDecoded: (String) -> Unit,
) : ImageAnalysis.Analyzer {
    private val reader = QRCodeReader()
    private val lastAttemptMs = AtomicLong(0L)

    override fun analyze(image: ImageProxy) {
        try {
            if (paused()) return
            val now = System.currentTimeMillis()
            if (now - lastAttemptMs.get() < 220L) return
            lastAttemptMs.set(now)
            val mediaImage = image.image ?: return
            val width = mediaImage.width
            val height = mediaImage.height
            if (width <= 0 || height <= 0) return
            val plane = image.planes[0]
            val buffer = plane.buffer.duplicate()
            val rowStride = plane.rowStride
            val yBytes = ByteArray(width * height)
            val row = ByteArray(width)
            for (r in 0 until height) {
                buffer.position(minOf(r * rowStride, buffer.limit()))
                val toRead = minOf(width, buffer.remaining())
                if (toRead <= 0) break
                buffer.get(row, 0, toRead)
                System.arraycopy(row, 0, yBytes, r * width, toRead)
            }
            val side = (minOf(width, height) * QR_ROI_FRACTION).toInt().coerceAtLeast(64)
            val cropLeft = ((width - side) / 2).coerceAtLeast(0)
            val cropTop = ((height - side) / 2).coerceAtLeast(0)
            val base: LuminanceSource = PlanarYUVLuminanceSource(
                yBytes,
                width,
                height,
                cropLeft,
                cropTop,
                side,
                side,
                false,
            )
            var source: LuminanceSource = base
            repeat(4) { attempt ->
                try {
                    val result = reader.decode(BinaryBitmap(HybridBinarizer(source)))
                    val text = result.text?.trim().orEmpty()
                    if (text.startsWith("telekin://pair")) {
                        onDecoded(text)
                        return
                    }
                } catch (_: Throwable) {
                    // 当前方向未识别，尝试旋转后的图像。
                }
                if (attempt < 3 && source.isRotateSupported) {
                    source = source.rotateCounterClockwise()
                }
            }
        } catch (_: Throwable) {
            // 单帧识别失败忽略
        } finally {
            image.close()
        }
    }
}
