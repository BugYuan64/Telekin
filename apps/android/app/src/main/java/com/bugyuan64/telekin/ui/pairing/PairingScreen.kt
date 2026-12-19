package com.bugyuan64.telekin.ui.pairing

import android.Manifest
import android.content.pm.PackageManager
import android.os.Handler
import android.os.Looper
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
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
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

/**
 * 扫码绑定页：CameraX 预览 + ZXing 离线识别电脑端二维码；
 * 识别后调用 `coreBridge.pairWithQr`，等待 Windows 端弹窗确认。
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
    val mainHandler = remember { Handler(Looper.getMainLooper()) }

    var hasPermission by remember {
        mutableStateOf(
            ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                PackageManager.PERMISSION_GRANTED,
        )
    }
    var busy by remember { mutableStateOf(false) }
    var errorText by remember { mutableStateOf<String?>(null) }
    var permissionRequested by remember { mutableStateOf(false) }
    val handled = remember { AtomicBoolean(false) }
    val busyFlag = remember { AtomicBoolean(false) }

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
        if (busyFlag.get() || !raw.startsWith("telekin://pair")) return
        if (!handled.compareAndSet(false, true)) return
        busyFlag.set(true)
        busy = true
        errorText = null
        scope.launch {
            val result = coreBridge.pairWithQr(raw)
            busy = false
            busyFlag.set(false)
            result.onSuccess { binding ->
                onPaired(binding)
            }.onFailure { err ->
                errorText = err.message ?: "配对失败，请刷新电脑端二维码后重试"
                handled.set(false)
            }
        }
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(Color.Black),
    ) {
        if (hasPermission) {
            AndroidView(
                modifier = Modifier.fillMaxSize(),
                factory = { ctx ->
                    PreviewView(ctx).apply {
                        implementationMode = PreviewView.ImplementationMode.COMPATIBLE
                        scaleType = PreviewView.ScaleType.FILL_CENTER
                    }
                },
                update = { previewView ->
                    val providerFuture = ProcessCameraProvider.getInstance(context)
                    providerFuture.addListener(
                        {
                            val provider = providerFuture.get()
                            val preview = Preview.Builder().build().also {
                                it.setSurfaceProvider(previewView.surfaceProvider)
                            }
                            val analysis = ImageAnalysis.Builder()
                                .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                                .build()
                            analysis.setAnalyzer(
                                Executors.newSingleThreadExecutor(),
                                QrCodeAnalyzer { text -> mainHandler.post { handleQr(text) } },
                            )
                            runCatching {
                                provider.unbindAll()
                                provider.bindToLifecycle(
                                    lifecycleOwner,
                                    CameraSelector.DEFAULT_BACK_CAMERA,
                                    preview,
                                    analysis,
                                )
                            }.onFailure { err ->
                                errorText = "无法启动相机: ${err.message}"
                            }
                        },
                        ContextCompat.getMainExecutor(context),
                    )
                },
            )
        } else {
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(24.dp),
                verticalArrangement = Arrangement.Center,
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(
                    text = "需要相机权限才能扫描电脑二维码",
                    style = MaterialTheme.typography.titleMedium,
                    color = Color.White,
                )
                Spacer(modifier = Modifier.height(12.dp))
                Button(
                    onClick = { permissionLauncher.launch(Manifest.permission.CAMERA) },
                    shape = RoundedCornerShape(12.dp),
                ) { Text("授予相机权限") }
            }
        }

        // 顶部栏
        Surface(
            modifier = Modifier
                .align(Alignment.TopCenter)
                .fillMaxSize(),
            color = Color.Transparent,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(top = 28.dp, start = 16.dp, end = 16.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Surface(
                    shape = RoundedCornerShape(16.dp),
                    color = Color(0xCC0F172A),
                    border = BorderStroke(1.dp, Color(0x33FFFFFF)),
                ) {
                    androidx.compose.foundation.layout.Row(
                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        IconButton(onClick = onCancel) {
                            Icon(Icons.Rounded.Close, contentDescription = "取消扫码", tint = Color.White)
                        }
                        Text(
                            text = "扫描电脑上的二维码",
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.SemiBold,
                            color = Color.White,
                            modifier = Modifier.weight(1f),
                        )
                        Spacer(modifier = Modifier.size(40.dp))
                    }
                }
                Spacer(modifier = Modifier.weight(1f))
                // 扫描框提示
                Box(
                    modifier = Modifier
                        .size(230.dp)
                        .background(Color.Transparent),
                )
                Spacer(modifier = Modifier.weight(1f))
                if (busy) {
                    Surface(
                        shape = RoundedCornerShape(14.dp),
                        color = Color(0xCC0F172A),
                    ) {
                        Column(
                            modifier = Modifier.padding(horizontal = 20.dp, vertical = 16.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(26.dp),
                                strokeWidth = 3.dp,
                                color = tokens.accentPrimary,
                            )
                            Spacer(modifier = Modifier.height(10.dp))
                            Text(
                                text = "等待电脑端确认绑定...",
                                color = Color.White,
                                style = MaterialTheme.typography.bodyMedium,
                            )
                        }
                    }
                } else {
                    Surface(
                        shape = RoundedCornerShape(14.dp),
                        color = Color(0xCC0F172A),
                    ) {
                        Text(
                            text = errorText ?: "将电脑端二维码放入取景框内，识别后请在电脑上点击「允许本次」或「始终信任」",
                            color = if (errorText != null) tokens.statusDanger else Color.White,
                            style = MaterialTheme.typography.bodySmall,
                            textAlign = TextAlign.Center,
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
                        )
                    }
                }
                Spacer(modifier = Modifier.height(28.dp))
            }
        }
    }

    DisposableEffect(Unit) {
        onDispose {
            handled.set(true)
        }
    }
}

private class QrCodeAnalyzer(
    private val onDecoded: (String) -> Unit,
) : ImageAnalysis.Analyzer {
    private val reader = QRCodeReader()
    private val lastAttemptMs = AtomicLong(0L)
    private val found = AtomicBoolean(false)

    override fun analyze(image: ImageProxy) {
        try {
            if (found.get()) return
            val now = System.currentTimeMillis()
            if (now - lastAttemptMs.get() < 250L) return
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
            val base: LuminanceSource =
                PlanarYUVLuminanceSource(yBytes, width, height, 0, 0, width, height, false)
            var source: LuminanceSource = base
            for (rotation in 0..3) {
                try {
                    val result = reader.decode(BinaryBitmap(HybridBinarizer(source)))
                    val text = result.text
                    if (!text.isNullOrBlank() && found.compareAndSet(false, true)) {
                        onDecoded(text.trim())
                        return
                    }
                } catch (_: Throwable) {
                    // 继续尝试旋转图
                }
                if (!source.isRotateSupported) break
                source = source.rotateCounterClockwise()
            }
        } catch (_: Throwable) {
            // 单帧识别失败忽略
        } finally {
            image.close()
        }
    }
}
