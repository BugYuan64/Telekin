package com.bugyuan64.telekin.ui.session

import android.graphics.SurfaceTexture
import android.view.Surface
import android.view.TextureView
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.viewinterop.AndroidView
import com.bugyuan64.telekin.core.CoreBridge
import java.util.concurrent.atomic.AtomicReference

/**
 * 共享的硬件解码视频输出视图：MediaCodec 解码直接渲染到 [SurfaceTexture]/[TextureView]。
 *
 * 使用 TextureView 而非 SurfaceView：视频位于 Compose `graphicsLayer`（缩放/平移）与圆角/裁剪容器内，
 * SurfaceView 的独立窗口图层在部分设备/变换下可能整块黑屏；TextureView 作为普通硬件加速视图参与
 * Compose 合成，并支持缩放、裁剪与 alpha。
 */
@Composable
fun RemoteVideoSurface(
    coreBridge: CoreBridge,
    modifier: Modifier = Modifier,
) {
    val boundSurface = remember { AtomicReference<Surface?>(null) }

    fun releaseBoundSurface() {
        boundSurface.getAndSet(null)?.let { surface ->
            runCatching { coreBridge.videoDecoder.detachSurface(surface) }
            runCatching { surface.release() }
        }
    }

    DisposableEffect(coreBridge) {
        onDispose {
            releaseBoundSurface()
        }
    }

    AndroidView(
        modifier = modifier,
        factory = { ctx ->
            TextureView(ctx).apply {
                surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                    override fun onSurfaceTextureAvailable(
                        surfaceTexture: SurfaceTexture,
                        width: Int,
                        height: Int,
                    ) {
                        // 替换旧 Surface 前先同步解绑解码器，避免 MediaCodec 仍绑定已释放 Surface。
                        releaseBoundSurface()
                        val surface = Surface(surfaceTexture)
                        boundSurface.set(surface)
                        coreBridge.videoDecoder.attachSurface(surface)
                    }

                    override fun onSurfaceTextureSizeChanged(
                        surfaceTexture: SurfaceTexture,
                        width: Int,
                        height: Int,
                    ) = Unit

                    override fun onSurfaceTextureDestroyed(surfaceTexture: SurfaceTexture): Boolean {
                        releaseBoundSurface()
                        return true
                    }

                    override fun onSurfaceTextureUpdated(surfaceTexture: SurfaceTexture) = Unit
                }
            }
        },
    )
}
