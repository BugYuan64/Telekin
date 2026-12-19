package com.bugyuan64.telekin.data

import android.content.Context
import android.content.SharedPreferences
import android.util.Log
import androidx.security.crypto.EncryptedSharedPreferences
import androidx.security.crypto.MasterKey
import org.json.JSONArray
import org.json.JSONObject
import uniffi.telekin_core.FfiPairingResult
import uniffi.telekin_core.deviceKeyFingerprint
import uniffi.telekin_core.generateDeviceKeypair
import java.util.UUID

/** 本机控制端 Ed25519 设备身份（私钥仅存 Android Keystore 加密存储）。 */
data class ControllerIdentity(
    val controllerId: String,
    val controllerName: String,
    val publicKey: String,
    val privateKey: String,
    val fingerprint: String,
)

/** Android 本地保存的一台已绑定 Windows 电脑。 */
data class BoundHostInfo(
    val hostId: String,
    val hostName: String,
    val signalingUrl: String,
    val hostPublicKey: String,
    val hostFingerprint: String,
    val pairedAtMs: Long,
)

/**
 * Android 本机配对存储：Google Keystore 加密保存控制端私钥与已绑定电脑列表。
 * 服务端不保存任何绑定信息；这里就是绑定关系的唯一来源。
 */
class PairingStore(context: Context) {
    private val appContext: Context = context.applicationContext
    private val lock = Any()

    @Volatile
    private var prefs: SharedPreferences? = null

    @Volatile
    private var initialized = false

    @Volatile
    private var encryptedFlag = false

    @Volatile
    private var memoryBindings: List<BoundHostInfo>? = null

    @Volatile
    private var memoryIdentity: ControllerIdentity? = null

    val isEncrypted: Boolean
        get() {
            ensureInitialized()
            return encryptedFlag
        }

    fun warmUp() {
        ensureInitialized()
    }

    private fun ensureInitialized() {
        if (initialized) return
        synchronized(lock) {
            if (initialized) return
            prefs = createEncryptedPrefs(appContext)
            encryptedFlag = prefs != null
            if (prefs == null) {
                Log.w(TAG, "EncryptedSharedPreferences 不可用，配对信息仅保存在本次进程内存中")
            }
            initialized = true
        }
    }

    private fun createEncryptedPrefs(context: Context): SharedPreferences? {
        return try {
            val masterKey = MasterKey.Builder(context)
                .setKeyScheme(MasterKey.KeyScheme.AES256_GCM)
                .build()
            EncryptedSharedPreferences.create(
                context,
                ENCRYPTED_PREFS_NAME,
                masterKey,
                EncryptedSharedPreferences.PrefKeyEncryptionScheme.AES256_SIV,
                EncryptedSharedPreferences.PrefValueEncryptionScheme.AES256_GCM,
            )
        } catch (t: Throwable) {
            Log.w(TAG, "初始化 EncryptedSharedPreferences 失败，尝试清理后重试", t)
            runCatching { context.deleteSharedPreferences(ENCRYPTED_PREFS_NAME) }
            try {
                val masterKey = MasterKey.Builder(context)
                    .setKeyScheme(MasterKey.KeyScheme.AES256_GCM)
                    .build()
                EncryptedSharedPreferences.create(
                    context,
                    ENCRYPTED_PREFS_NAME,
                    masterKey,
                    EncryptedSharedPreferences.PrefKeyEncryptionScheme.AES256_SIV,
                    EncryptedSharedPreferences.PrefValueEncryptionScheme.AES256_GCM,
                )
            } catch (second: Throwable) {
                Log.w(TAG, "清理后仍无法初始化加密存储", second)
                null
            }
        }
    }

    /** 加载或生成控制端设备身份（controller_id + Ed25519 密钥对）。 */
    fun ensureIdentity(displayName: String): ControllerIdentity {
        ensureInitialized()
        synchronized(lock) {
            val stored = readIdentityLocked()
            if (stored != null) return stored
            val cleanName = displayName.trim().ifEmpty { "Android 手机" }
            val idToken = UUID.randomUUID().toString().replace("-", "").take(12)
            val controllerId = "android-$idToken"
            val keypair = runCatching { generateDeviceKeypair() }.getOrElse { t ->
                Log.e(TAG, "生成 Ed25519 密钥失败", t)
                throw IllegalStateException("无法生成设备密钥: ${t.message}", t)
            }
            val fingerprint = runCatching { deviceKeyFingerprint(keypair.publicKey) }
                .getOrDefault("")
            val identity = ControllerIdentity(
                controllerId = controllerId,
                controllerName = cleanName,
                publicKey = keypair.publicKey,
                privateKey = keypair.privateKey,
                fingerprint = fingerprint,
            )
            writeIdentityLocked(identity)
            return identity
        }
    }

    private fun readIdentityLocked(): ControllerIdentity? {
        val memory = memoryIdentity
        val p = prefs
        if (p == null) return memory
        return try {
            val id = p.getString(KEY_CONTROLLER_ID, null)?.takeIf { it.isNotBlank() } ?: return memory
            val name = p.getString(KEY_CONTROLLER_NAME, null)?.takeIf { it.isNotBlank() } ?: "Android 手机"
            val pub = p.getString(KEY_PUBLIC_KEY, null)?.takeIf { it.isNotBlank() } ?: return memory
            val priv = p.getString(KEY_PRIVATE_KEY, null)?.takeIf { it.isNotBlank() } ?: return memory
            val fp = p.getString(KEY_FINGERPRINT, null) ?: ""
            ControllerIdentity(id, name, pub, priv, fp)
        } catch (t: Throwable) {
            Log.w(TAG, "读取本机设备身份失败", t)
            memory
        }
    }

    private fun writeIdentityLocked(identity: ControllerIdentity) {
        memoryIdentity = identity
        val p = prefs ?: return
        try {
            p.edit()
                .putString(KEY_CONTROLLER_ID, identity.controllerId)
                .putString(KEY_CONTROLLER_NAME, identity.controllerName)
                .putString(KEY_PUBLIC_KEY, identity.publicKey)
                .putString(KEY_PRIVATE_KEY, identity.privateKey)
                .putString(KEY_FINGERPRINT, identity.fingerprint)
                .apply()
        } catch (t: Throwable) {
            Log.w(TAG, "保存本机设备身份失败", t)
        }
    }

    fun loadBindings(): List<BoundHostInfo> {
        ensureInitialized()
        synchronized(lock) {
            val p = prefs ?: return memoryBindings ?: emptyList()
            val raw = try {
                p.getString(KEY_BINDINGS, null)
            } catch (t: Throwable) {
                Log.w(TAG, "读取绑定列表失败", t)
                null
            } ?: return emptyList()
            return decodeBindings(raw)
        }
    }

    fun addBinding(result: FfiPairingResult): BoundHostInfo {
        val binding = BoundHostInfo(
            hostId = result.hostId,
            hostName = result.hostName.ifBlank { result.hostId },
            signalingUrl = result.signalingUrl,
            hostPublicKey = result.hostPublicKey,
            hostFingerprint = result.hostPublicKeyFingerprint,
            pairedAtMs = System.currentTimeMillis(),
        )
        ensureInitialized()
        synchronized(lock) {
            val current = loadBindings().filterNot { it.hostId == binding.hostId }
            saveBindingsLocked(listOf(binding) + current)
        }
        return binding
    }

    fun removeBinding(hostId: String): BoundHostInfo? {
        ensureInitialized()
        synchronized(lock) {
            val current = loadBindings()
            val removed = current.firstOrNull { it.hostId == hostId }
            saveBindingsLocked(current.filterNot { it.hostId == hostId })
            return removed
        }
    }

    private fun loadBindingsLocked(): List<BoundHostInfo> = loadBindings()

    private fun saveBindingsLocked(bindings: List<BoundHostInfo>) {
        memoryBindings = bindings
        val p = prefs ?: return
        try {
            p.edit().putString(KEY_BINDINGS, encodeBindings(bindings)).apply()
        } catch (t: Throwable) {
            Log.w(TAG, "保存绑定列表失败", t)
        }
    }

    private fun encodeBindings(bindings: List<BoundHostInfo>): String {
        val array = JSONArray()
        for (binding in bindings) {
            array.put(
                JSONObject().apply {
                    put("host_id", binding.hostId)
                    put("host_name", binding.hostName)
                    put("signaling_url", binding.signalingUrl)
                    put("host_public_key", binding.hostPublicKey)
                    put("host_fingerprint", binding.hostFingerprint)
                    put("paired_at_ms", binding.pairedAtMs)
                },
            )
        }
        return array.toString()
    }

    private fun decodeBindings(raw: String): List<BoundHostInfo> {
        return try {
            val array = JSONArray(raw)
            buildList {
                for (i in 0 until array.length()) {
                    val obj = array.optJSONObject(i) ?: continue
                    val hostId = obj.optString("host_id", "").trim()
                    val hostName = obj.optString("host_name", "").trim()
                    val signalingUrl = obj.optString("signaling_url", "").trim()
                    val hostPublicKey = obj.optString("host_public_key", "").trim()
                    if (hostId.isEmpty() || signalingUrl.isEmpty() || hostPublicKey.isEmpty()) continue
                    add(
                        BoundHostInfo(
                            hostId = hostId,
                            hostName = hostName.ifEmpty { hostId },
                            signalingUrl = signalingUrl,
                            hostPublicKey = hostPublicKey,
                            hostFingerprint = obj.optString("host_fingerprint", ""),
                            pairedAtMs = obj.optLong("paired_at_ms", 0L),
                        ),
                    )
                }
            }
        } catch (t: Throwable) {
            Log.w(TAG, "解析绑定列表失败", t)
            emptyList()
        }
    }

    companion object {
        private const val TAG = "PairingStore"
        private const val ENCRYPTED_PREFS_NAME = "telekin_pairings_v1"
        private const val KEY_CONTROLLER_ID = "controller_id"
        private const val KEY_CONTROLLER_NAME = "controller_name"
        private const val KEY_PUBLIC_KEY = "controller_public_key"
        private const val KEY_PRIVATE_KEY = "controller_private_key"
        private const val KEY_FINGERPRINT = "controller_fingerprint"
        private const val KEY_BINDINGS = "bindings_json"
    }
}
