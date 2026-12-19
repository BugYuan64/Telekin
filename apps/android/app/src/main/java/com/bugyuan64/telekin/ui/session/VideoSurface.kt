package com.bugyuan64.telekin.ui.session

import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.viewinterop.AndroidView
import com.bugyuan64.telekin.core.CoreBridge
import java.util.concurrent.atomic.AtomicReference

/**
 * 共享的硬件解码视频 Surface：将 MediaCodec 输出直接渲染到 SurfaceView。
 * MainScreen 顶部电脑窗口与全屏 SessionScreen 复用同一解码器，切换界面时自动重新挂接 Surface。
 */
@Composable
fun RemoteVideoSurface(
    coreBridge: CoreBridge,
    modifier: Modifier = Modifier,
) {
    val boundSurface = remember { AtomicReference<Surface?>(null) }

    DisposableEffect(coreBridge) {
        onDispose {
            boundSurface.getAndSet(null)?.let { surface ->
                runCatching { coreBridge.videoDecoder.detachSurface(surface) }
            }
        }
    }

    AndroidView(
        modifier = modifier,
        factory = { ctx ->
            SurfaceView(ctx).apply {
                holder.addCallback(
                    object : SurfaceHolder.Callback {
                        override fun surfaceCreated(holder: SurfaceHolder) {
                            boundSurface.set(holder.surface)
                            coreBridge.videoDecoder.attachSurface(holder.surface)
                        }

                        override fun surfaceChanged(
                            holder: SurfaceHolder,
                            format: Int,
                            width: Int,
                            height: Int,
                        ) {
                            if (holder.surface.isValid) {
                                boundSurface.set(holder.surface)
                                coreBridge.videoDecoder.attachSurface(holder.surface)
                            }
                        }

                        override fun surfaceDestroyed(holder: SurfaceHolder) {
                            boundSurface.compareAndSet(holder.surface, null)
                            coreBridge.videoDecoder.detachSurface(holder.surface)
                        }
                    },
                )
            }
        },
    )
}
