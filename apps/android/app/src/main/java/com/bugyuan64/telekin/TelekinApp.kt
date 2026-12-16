package com.bugyuan64.telekin

import android.app.Application
import com.bugyuan64.telekin.core.CoreBridge

/**
 * Application entry point holding the process-wide [CoreBridge] singleton.
 *
 * Startup keeps the main thread free of Android Keystore IPC, MediaCodec probing, and Rust FFI
 * calls: [CoreBridge] initializes lazily and [CoreBridge.restoreSession] warms up encrypted
 * storage, probes video decoder capabilities, and restores the bound server token on `Dispatchers.IO`.
 */
class TelekinApp : Application() {

    lateinit var coreBridge: CoreBridge
        private set

    override fun onCreate() {
        super.onCreate()
        coreBridge = CoreBridge(this)
        coreBridge.restoreSession()
    }

    override fun onTerminate() {
        if (::coreBridge.isInitialized) {
            coreBridge.shutdown()
        }
        super.onTerminate()
    }
}
