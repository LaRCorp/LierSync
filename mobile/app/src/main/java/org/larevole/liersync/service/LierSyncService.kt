// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only
package org.larevole.liersync.service

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Environment
import android.os.FileObserver
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.compose.runtime.Immutable
import androidx.core.content.FileProvider
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong
import org.json.JSONArray
import org.json.JSONObject
import org.larevole.liersync.nativebridge.ChannelItem
import org.larevole.liersync.nativebridge.LierSyncNative
import org.larevole.liersync.nativebridge.MobileEvent
import org.larevole.liersync.nativebridge.NodeInfo
import org.larevole.liersync.nativebridge.PeerItem
import org.larevole.liersync.nativebridge.SyncPreviewDto
import org.larevole.liersync.nativebridge.TrustedPeerItem
import org.larevole.liersync.ui.ClipboardSyncActivity
import org.larevole.liersync.ui.MainActivity
import java.io.ByteArrayOutputStream
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

@Immutable
data class LogEntry(
    val id: Long,
    val text: String
)

@Immutable
data class ClipboardRecord(
    val time: String,
    val direction: String,
    val peer: String,
    val preview: String
)

@Immutable
data class TransferHistoryItem(
    val id: String,
    val time: String,
    val fileName: String,
    val peer: String,
    val displayPath: String,
    val contentUri: String?,
    val bytes: Long,
    val isSent: Boolean
)

fun tr(lang: String, ru: String, en: String): String = if (lang == "en") en else ru

@Immutable
data class PendingIncomingOffer(
    val transferId: String,
    val fromPeer: String,
    val peerTrusted: Boolean,
    val medium: String,
    val fileName: String,
    val relPath: String?,
    val fileSize: Long
)

@Immutable
data class MobileSharedFolder(
    val id: String,
    val dirPath: String,
    val remoteAddr: String,
    val autoSync: Boolean,
    val directionCode: String, // "bidirectional" | "send_only" | "receive_only"
    val status: String,
    val preview: SyncPreviewDto? = null,
    val safTreeUri: String? = null,
    val targetMode: String = "peer", // "peer" | "local" | "ftp"
    val localTargetPath: String = "",
    val localTargetSafUri: String? = null,
    val ftpHost: String = "192.168.43.1",
    val ftpPort: Int = 2121,
    val ftpUser: String = "",
    val ftpPass: String = "",
    val ftpPath: String = "/",
    val conflictPolicy: String = "keep_both", // "keep_both" | "keep_local" | "keep_remote"
    val legacyPolicy: String = "keep" // "keep" | "archive" | "delete"
) {
    fun directionLabel(lang: String = LierSyncState.language.value): String = when (directionCode) {
        "send_only" -> tr(lang, "Отправитель", "Send only")
        "receive_only" -> tr(lang, "Получатель", "Receive only")
        else -> tr(lang, "Общая", "Both")
    }

    fun targetModeLabel(lang: String = LierSyncState.language.value): String = when (targetMode) {
        "local" -> tr(lang, "Локальная", "Local")
        "ftp" -> "FTP"
        else -> "P2P"
    }

    fun targetSummary(): String = when (targetMode) {
        "local" -> localTargetPath.ifBlank { "-" }
        "ftp" -> "ftp://$ftpHost:$ftpPort$ftpPath"
        else -> remoteAddr.ifBlank { "-" }
    }

    fun toFtpConfigJson(): String = JSONObject().apply {
        put("host", ftpHost)
        put("port", ftpPort)
        put("username", ftpUser)
        put("password", ftpPass)
        put("remote_dir", ftpPath.ifBlank { "/" })
    }.toString()

    fun legacyPolicyLabel(lang: String = LierSyncState.language.value): String = when (legacyPolicy) {
        "archive" -> tr(lang, "В архив", "Archive")
        "delete" -> tr(lang, "Удалять лишние", "Delete extra")
        else -> tr(lang, "Не трогать старые", "Keep old")
    }

    fun legacyPolicyDescription(lang: String = LierSyncState.language.value): String = when (legacyPolicy) {
        "archive" -> tr(
            lang,
            "Старые/лишние файлы перемещаются в .liersync-archive/ вместо удаления.",
            "Extra/old files are moved to .liersync-archive/ instead of being deleted."
        )
        "delete" -> tr(
            lang,
            "Приёмник зеркалируется: старые/лишние файлы удаляются.",
            "Target mirrors source: extra/old files are deleted."
        )
        else -> tr(
            lang,
            "Новые и изменённые файлы передаются; старые файлы на приёмнике не удаляются.",
            "New and modified files sync; old/extra files on target remain untouched."
        )
    }
}

object LierSyncState {
    private val _nodeInfo = MutableStateFlow<NodeInfo?>(null)
    val nodeInfo = _nodeInfo.asStateFlow()

    private val _peers = MutableStateFlow<List<PeerItem>>(emptyList())
    val peers = _peers.asStateFlow()

    private val _channels = MutableStateFlow<List<ChannelItem>>(emptyList())
    val channels = _channels.asStateFlow()

    private val _logs = MutableStateFlow<List<LogEntry>>(emptyList())
    val logs = _logs.asStateFlow()
    private val nextLogId = AtomicLong(1L)

    private val _ecoBackground = MutableStateFlow(true)
    val ecoBackground = _ecoBackground.asStateFlow()

    private val _transferHistory = MutableStateFlow<List<TransferHistoryItem>>(emptyList())
    val transferHistory = _transferHistory.asStateFlow()

    private val _clipboardHistory = MutableStateFlow<List<ClipboardRecord>>(emptyList())
    val clipboardHistory = _clipboardHistory.asStateFlow()

    private val _autoClipboard = MutableStateFlow(false)
    val autoClipboard = _autoClipboard.asStateFlow()

    private val _sharedFolders = MutableStateFlow<List<MobileSharedFolder>>(emptyList())
    val sharedFolders = _sharedFolders.asStateFlow()

    private val _targetAddr = MutableStateFlow("192.168.43.100:47789")
    val targetAddr = _targetAddr.asStateFlow()

    private val _channelPolicy = MutableStateFlow("Авто (Wi-Fi -> USB/Direct -> Bluetooth -> Relay)")
    val channelPolicy = _channelPolicy.asStateFlow()

    private val _relayEndpoint = MutableStateFlow("")
    val relayEndpoint = _relayEndpoint.asStateFlow()

    private val _language = MutableStateFlow("ru")
    val language = _language.asStateFlow()

    private val _encryptTransport = MutableStateFlow(true)
    val encryptTransport = _encryptTransport.asStateFlow()

    private val _whitelistOnly = MutableStateFlow(false)
    val whitelistOnly = _whitelistOnly.asStateFlow()

    private val _pairingPin = MutableStateFlow(
        String.format(Locale.US, "%06d", java.security.SecureRandom().nextInt(1_000_000))
    )
    val pairingPin = _pairingPin.asStateFlow()

    private val _trustedPeers = MutableStateFlow<List<TrustedPeerItem>>(emptyList())
    val trustedPeers = _trustedPeers.asStateFlow()

    private val _btDevices = MutableStateFlow<List<BtDeviceItem>>(emptyList())
    val btDevices = _btDevices.asStateFlow()

    private val _selectedBtMac = MutableStateFlow("")
    val selectedBtMac = _selectedBtMac.asStateFlow()

    private val _incomingPolicy = MutableStateFlow("ask_always") // "ask_always" | "trusted_only" | "auto_accept"
    val incomingPolicy = _incomingPolicy.asStateFlow()

    private val _confirmOutgoingSend = MutableStateFlow(true)
    val confirmOutgoingSend = _confirmOutgoingSend.asStateFlow()

    private val _pendingIncoming = MutableStateFlow<List<PendingIncomingOffer>>(emptyList())
    val pendingIncoming = _pendingIncoming.asStateFlow()

    private val btPendingCallbacks = ConcurrentHashMap<String, (Boolean) -> Unit>()
    private val batchPeerDecisions = ConcurrentHashMap<String, Pair<Boolean, Long>>()

    fun setIncomingPolicy(policy: String) {
        val norm = when (policy) {
            "trusted_only", "auto_accept" -> policy
            else -> "ask_always"
        }
        _incomingPolicy.value = norm
        saveToDisk()
        pushSecurityToNative()
    }

    fun setConfirmOutgoingSend(enabled: Boolean) {
        _confirmOutgoingSend.value = enabled
        saveToDisk()
    }

    fun enqueueIncomingOffer(offer: PendingIncomingOffer, btCallback: ((Boolean) -> Unit)? = null) {
        val now = System.currentTimeMillis()
        batchPeerDecisions.entries.removeIf { it.value.second <= now }
        val cached = batchPeerDecisions[offer.fromPeer]
        if (cached != null) {
            if (btCallback != null) {
                btCallback(cached.first)
            } else {
                LierSyncNative.respondIncomingTransfer(offer.transferId, cached.first)
            }
            return
        }
        if (btCallback != null) {
            btPendingCallbacks[offer.transferId] = btCallback
        }
        _pendingIncoming.value = _pendingIncoming.value + offer
    }

    fun respondIncomingOffer(transferId: String, accepted: Boolean) {
        val offer = _pendingIncoming.value.firstOrNull { it.transferId == transferId }
        _pendingIncoming.value = _pendingIncoming.value.filterNot { it.transferId == transferId }
        val btCb = btPendingCallbacks.remove(transferId)
        if (btCb != null) {
            btCb(accepted)
        } else if (LierSyncNative.nativeLoaded) {
            LierSyncNative.respondIncomingTransfer(transferId, accepted)
        }
        if (offer != null) {
            val l = _language.value
            val verb = if (accepted) tr(l, "Принят входящий файл", "Accepted incoming file")
            else tr(l, "Отклонён входящий файл", "Rejected incoming file")
            addLog("$verb: ${offer.fileName} (${offer.fromPeer})")
        }
    }

    fun respondIncomingOfferAll(fromPeer: String, accepted: Boolean) {
        batchPeerDecisions[fromPeer] = accepted to (System.currentTimeMillis() + 15_000L)
        val matching = _pendingIncoming.value.filter { it.fromPeer == fromPeer }
        _pendingIncoming.value = _pendingIncoming.value.filterNot { it.fromPeer == fromPeer }
        for (offer in matching) {
            val btCb = btPendingCallbacks.remove(offer.transferId)
            if (btCb != null) {
                btCb(accepted)
            } else if (LierSyncNative.nativeLoaded) {
                LierSyncNative.respondIncomingTransfer(offer.transferId, accepted)
            }
        }
        val l = _language.value
        val verb = if (accepted) tr(l, "Приняты все файлы от", "Accepted all files from")
        else tr(l, "Отклонены все файлы от", "Rejected all files from")
        addLog("$verb (${matching.size}): $fromPeer")
    }

    fun awaitIncomingDecisionBlocking(
        transferId: String,
        fromPeer: String,
        peerTrusted: Boolean,
        medium: String,
        fileName: String,
        relPath: String?,
        fileSize: Long
    ): Boolean {
        val pol = _incomingPolicy.value
        if (pol == "auto_accept") return true
        if (pol == "trusted_only" && peerTrusted) return true
        val now = System.currentTimeMillis()
        batchPeerDecisions[fromPeer]?.let { (allowed, exp) ->
            if (exp > now) return allowed
        }
        val latch = CountDownLatch(1)
        var result = false
        enqueueIncomingOffer(
            PendingIncomingOffer(
                transferId = transferId,
                fromPeer = fromPeer,
                peerTrusted = peerTrusted,
                medium = medium,
                fileName = fileName,
                relPath = relPath,
                fileSize = fileSize
            )
        ) { allowed ->
            result = allowed
            latch.countDown()
        }
        runCatching { latch.await(120, TimeUnit.SECONDS) }
        btPendingCallbacks.remove(transferId)
        return result
    }

    fun setBtDevices(list: List<BtDeviceItem>) {
        _btDevices.value = list
        if (_selectedBtMac.value.isBlank() && list.isNotEmpty()) {
            _selectedBtMac.value = list.first().mac
        }
    }

    fun selectBtMac(mac: String) {
        _selectedBtMac.value = mac
    }

    private val _pendingShareFiles = MutableStateFlow<List<String>>(emptyList())
    val pendingShareFiles = _pendingShareFiles.asStateFlow()

    private val _remoteActivity = MutableStateFlow<String?>(null)
    val remoteActivity = _remoteActivity.asStateFlow()

    fun setRemoteActivity(msg: String?) {
        _remoteActivity.value = msg
    }

    fun addPendingShareFiles(paths: List<String>) {
        _pendingShareFiles.value = (_pendingShareFiles.value + paths).distinct()
    }

    fun consumePendingShareFiles(): List<String> {
        val list = _pendingShareFiles.value
        _pendingShareFiles.value = emptyList()
        return list
    }

    @Volatile
    var isUiVisible: Boolean = true
        private set

    @Volatile
    internal var onWakeNeeded: (() -> Unit)? = null

    fun setUiVisible(visible: Boolean) {
        if (isUiVisible != visible) {
            isUiVisible = visible
            onWakeNeeded?.invoke()
        }
    }

    @Volatile
    private var configFile: File? = null

    @Volatile
    internal var onLanguageUpdated: (() -> Unit)? = null

    fun initPersistence(filesDir: File) {
        configFile = File(filesDir, "mobile_config.json")
        loadFromDisk()
    }

    private fun loadFromDisk() {
        val file = configFile ?: return
        if (!file.exists()) return
        runCatching {
            val root = JSONObject(file.readText())
            _language.value = if (root.optString("language") == "en") "en" else "ru"
            _autoClipboard.value = root.optBoolean("auto_clipboard", false)
            root.optString("target_addr").takeIf { it.isNotBlank() }?.let { _targetAddr.value = it }
            root.optString("channel_policy").takeIf { it.isNotBlank() }?.let { _channelPolicy.value = it }
            _relayEndpoint.value = root.optString("relay_endpoint", "")
            _encryptTransport.value = root.optBoolean("encrypt_transport", true)
            _whitelistOnly.value = root.optBoolean("whitelist_only", false)
            _ecoBackground.value = root.optBoolean("eco_background", true)
            _incomingPolicy.value = root.optString("incoming_policy", "ask_always").ifBlank { "ask_always" }
            _confirmOutgoingSend.value = root.optBoolean("confirm_outgoing_send", true)
            root.optString("pairing_pin").takeIf { it.isNotBlank() }?.let { _pairingPin.value = it }

            val tpArr = root.optJSONArray("trusted_peers")
            if (tpArr != null) {
                val tpList = buildList {
                    for (i in 0 until tpArr.length()) {
                        val o = tpArr.getJSONObject(i)
                        val did = o.optString("device_id")
                        val fp = o.optString("fingerprint")
                        if (did.isNotBlank() || fp.isNotBlank()) {
                            add(
                                TrustedPeerItem(
                                    deviceId = did,
                                    deviceName = o.optString("device_name"),
                                    fingerprint = fp,
                                    addedAt = o.optString("added_at")
                                )
                            )
                        }
                    }
                }
                _trustedPeers.value = tpList
            }

            val foldersArr = root.optJSONArray("shared_folders")
            if (foldersArr != null) {
                val lang = _language.value
                val list = buildList {
                    for (i in 0 until foldersArr.length()) {
                        val o = foldersArr.getJSONObject(i)
                        val fid = o.optString("id")
                        val dirPath = o.optString("dir_path")
                        if (fid.isNotBlank() && dirPath.isNotBlank()) {
                            File(dirPath).mkdirs()
                            LierSyncNative.registerSharedFolder(fid, dirPath)
                            val dirCode = o.optString("direction_code", "bidirectional")
                            val auto = o.optBoolean("auto_sync", true)
                            val safUri = o.optString("saf_tree_uri").takeIf { it.isNotBlank() }
                            val f = MobileSharedFolder(
                                id = fid,
                                dirPath = dirPath,
                                remoteAddr = o.optString("remote_addr", _targetAddr.value),
                                autoSync = auto,
                                directionCode = dirCode,
                                status = if (auto) tr(lang, "Авто", "Auto") else tr(lang, "Ручной", "Manual"),
                                safTreeUri = safUri,
                                targetMode = o.optString("target_mode", "peer").ifBlank { "peer" },
                                localTargetPath = o.optString("local_target_path", ""),
                                localTargetSafUri = o.optString("local_target_saf_uri").takeIf { it.isNotBlank() },
                                ftpHost = o.optString("ftp_host", "192.168.43.1").ifBlank { "192.168.43.1" },
                                ftpPort = o.optInt("ftp_port", 2121),
                                ftpUser = o.optString("ftp_user", ""),
                                ftpPass = o.optString("ftp_pass", ""),
                                ftpPath = o.optString("ftp_path", "/").ifBlank { "/" },
                                conflictPolicy = o.optString("conflict_policy", "keep_both").ifBlank { "keep_both" },
                                legacyPolicy = o.optString("legacy_policy", "keep").ifBlank { "keep" }
                            )
                            add(f.copy(status = "${f.status} · ${f.directionLabel(lang)}"))
                        }
                    }
                }
                _sharedFolders.value = list
            }

            val histArr = root.optJSONArray("transfer_history")
            if (histArr != null) {
                val list = buildList {
                    for (i in 0 until histArr.length()) {
                        val o = histArr.getJSONObject(i)
                        add(
                            TransferHistoryItem(
                                id = o.optString("id", "h_$i"),
                                time = o.optString("time"),
                                fileName = o.optString("file_name"),
                                peer = o.optString("peer"),
                                displayPath = o.optString("display_path"),
                                contentUri = o.optString("content_uri").takeIf { it.isNotBlank() && it != "null" },
                                bytes = o.optLong("bytes"),
                                isSent = o.optBoolean("is_sent", false)
                            )
                        )
                    }
                }
                _transferHistory.value = list
            }
        }
    }

    @Synchronized
    fun saveToDisk() {
        val file = configFile ?: return
        runCatching {
            val root = JSONObject().apply {
                put("language", _language.value)
                put("auto_clipboard", _autoClipboard.value)
                put("target_addr", _targetAddr.value)
                put("channel_policy", _channelPolicy.value)
                put("relay_endpoint", _relayEndpoint.value)
                put("encrypt_transport", _encryptTransport.value)
                put("whitelist_only", _whitelistOnly.value)
                put("eco_background", _ecoBackground.value)
                put("incoming_policy", _incomingPolicy.value)
                put("confirm_outgoing_send", _confirmOutgoingSend.value)
                put("pairing_pin", _pairingPin.value)

                val tpArr = JSONArray()
                for (tp in _trustedPeers.value) {
                    tpArr.put(
                        JSONObject().apply {
                            put("device_id", tp.deviceId)
                            put("device_name", tp.deviceName)
                            put("fingerprint", tp.fingerprint)
                            put("added_at", tp.addedAt)
                        }
                    )
                }
                put("trusted_peers", tpArr)

                val fArr = JSONArray()
                for (f in _sharedFolders.value) {
                    fArr.put(
                        JSONObject().apply {
                            put("id", f.id)
                            put("dir_path", f.dirPath)
                            put("remote_addr", f.remoteAddr)
                            put("auto_sync", f.autoSync)
                            put("direction_code", f.directionCode)
                            if (!f.safTreeUri.isNullOrBlank()) {
                                put("saf_tree_uri", f.safTreeUri)
                            }
                            put("target_mode", f.targetMode)
                            put("local_target_path", f.localTargetPath)
                            if (!f.localTargetSafUri.isNullOrBlank()) {
                                put("local_target_saf_uri", f.localTargetSafUri)
                            }
                            put("ftp_host", f.ftpHost)
                            put("ftp_port", f.ftpPort)
                            put("ftp_user", f.ftpUser)
                            put("ftp_pass", f.ftpPass)
                            put("ftp_path", f.ftpPath)
                            put("conflict_policy", f.conflictPolicy)
                            put("legacy_policy", f.legacyPolicy)
                        }
                    )
                }
                put("shared_folders", fArr)

                val hArr = JSONArray()
                for (h in _transferHistory.value.take(60)) {
                    hArr.put(
                        JSONObject().apply {
                            put("id", h.id)
                            put("time", h.time)
                            put("file_name", h.fileName)
                            put("peer", h.peer)
                            put("display_path", h.displayPath)
                            put("content_uri", h.contentUri ?: "")
                            put("bytes", h.bytes)
                            put("is_sent", h.isSent)
                        }
                    )
                }
                put("transfer_history", hArr)
            }
            file.writeText(root.toString())
        }
    }

    fun setNodeInfo(info: NodeInfo?) {
        if (_nodeInfo.value != info) _nodeInfo.value = info
    }

    fun setPeers(list: List<PeerItem>) {
        if (_peers.value != list) _peers.value = list
    }

    fun setChannels(list: List<ChannelItem>) {
        if (_channels.value != list) _channels.value = list
    }

    fun setAutoClipboard(enabled: Boolean) {
        _autoClipboard.value = enabled
        saveToDisk()
        val l = _language.value
        addLog(
            if (enabled) tr(l, "Автосинхронизация буфера включена", "Auto-clipboard enabled")
            else tr(l, "Автосинхронизация буфера выключена", "Auto-clipboard disabled")
        )
    }

    fun setLanguage(lang: String) {
        val norm = if (lang == "en") "en" else "ru"
        if (_language.value == norm) return
        _language.value = norm
        _sharedFolders.value = _sharedFolders.value.map { f ->
            val mode = if (f.autoSync) tr(norm, "Авто", "Auto") else tr(norm, "Ручной", "Manual")
            f.copy(status = "$mode · ${f.directionLabel(norm)}")
        }
        setChannels(
            LierSyncNative.parseChannels(
                LierSyncNative.getChannelsJson(_relayEndpoint.value, norm)
            )
        )
        saveToDisk()
        addLog(tr(norm, "Язык: Русский", "Language: English"))
        onLanguageUpdated?.invoke()
    }

    fun setTargetAddr(addr: String) {
        if (_targetAddr.value != addr) {
            _targetAddr.value = addr
            saveToDisk()
        }
    }

    fun setChannelPolicy(policy: String) {
        _channelPolicy.value = policy
        saveToDisk()
        addLog("${tr(_language.value, "Режим канала", "Channel mode")}: $policy")
    }

    fun setRelayEndpoint(endpoint: String) {
        _relayEndpoint.value = endpoint
        setChannels(
            LierSyncNative.parseChannels(
                LierSyncNative.getChannelsJson(endpoint, _language.value)
            )
        )
        saveToDisk()
    }

    fun setEcoBackground(enabled: Boolean) {
        if (_ecoBackground.value != enabled) {
            _ecoBackground.value = enabled
            saveToDisk()
            onWakeNeeded?.invoke()
            val l = _language.value
            addLog(
                if (enabled) tr(l, "Включён экономичный фон", "Eco background mode enabled")
                else tr(l, "Включён быстрый фон", "Fast background mode enabled")
            )
        }
    }

    fun addLog(msg: String) {
        val ts = SimpleDateFormat("HH:mm:ss", Locale.getDefault()).format(Date())
        val entry = LogEntry(nextLogId.getAndIncrement(), "[$ts] $msg")
        _logs.value = (listOf(entry) + _logs.value).take(150)
    }

    fun addTransferRecord(
        fileName: String,
        peer: String,
        displayPath: String,
        contentUri: String?,
        bytes: Long,
        isSent: Boolean
    ) {
        val ts = SimpleDateFormat("HH:mm:ss", Locale.getDefault()).format(Date())
        val item = TransferHistoryItem(
            id = "${System.nanoTime()}",
            time = ts,
            fileName = fileName,
            peer = peer,
            displayPath = displayPath,
            contentUri = contentUri,
            bytes = bytes,
            isSent = isSent
        )
        _transferHistory.value = (listOf(item) + _transferHistory.value).take(60)
        saveToDisk()
    }

    fun clearTransferHistory() {
        _transferHistory.value = emptyList()
        saveToDisk()
    }

    fun addClipboardRecord(direction: String, peer: String, preview: String) {
        val ts = SimpleDateFormat("HH:mm:ss", Locale.getDefault()).format(Date())
        _clipboardHistory.value = (listOf(ClipboardRecord(ts, direction, peer, preview)) + _clipboardHistory.value).take(50)
    }

    fun addOrUpdateFolder(folder: MobileSharedFolder) {
        val current = _sharedFolders.value.toMutableList()
        val idx = current.indexOfFirst { it.id == folder.id }
        if (idx >= 0) current[idx] = folder else current.add(folder)
        _sharedFolders.value = current
        saveToDisk()
    }

    fun removeFolder(folderId: String) {
        _sharedFolders.value = _sharedFolders.value.filterNot { it.id == folderId }
        saveToDisk()
    }

    fun setEncryptTransport(enabled: Boolean) {
        _encryptTransport.value = enabled
        saveToDisk()
        pushSecurityToNative()
    }

    fun setWhitelistOnly(enabled: Boolean) {
        _whitelistOnly.value = enabled
        saveToDisk()
        pushSecurityToNative()
    }

    fun rotatePairingPin() {
        _pairingPin.value = String.format(Locale.US, "%06d", java.security.SecureRandom().nextInt(1_000_000))
        saveToDisk()
        pushSecurityToNative()
    }

    fun addTrustedPeer(peer: TrustedPeerItem) {
        val current = _trustedPeers.value.toMutableList()
        val idx = current.indexOfFirst {
            (peer.deviceId.isNotBlank() && it.deviceId == peer.deviceId) ||
                (peer.fingerprint.isNotBlank() && it.fingerprint == peer.fingerprint)
        }
        if (idx >= 0) current[idx] = peer else current.add(peer)
        _trustedPeers.value = current
        saveToDisk()
        pushSecurityToNative()
    }

    fun removeTrustedPeer(idOrFp: String) {
        _trustedPeers.value = _trustedPeers.value.filterNot {
            it.deviceId == idOrFp || it.fingerprint == idOrFp
        }
        saveToDisk()
        pushSecurityToNative()
    }

    fun pushSecurityToNative() {
        if (!LierSyncNative.nativeLoaded) return
        val obj = JSONObject().apply {
            put("encrypt_transport", _encryptTransport.value)
            put("whitelist_only", _whitelistOnly.value)
            put("pairing_pin", _pairingPin.value)
            put("incoming_policy", _incomingPolicy.value)
            val arr = JSONArray()
            for (tp in _trustedPeers.value) {
                arr.put(
                    JSONObject().apply {
                        put("device_id", tp.deviceId)
                        put("device_name", tp.deviceName)
                        put("fingerprint", tp.fingerprint)
                        put("added_at", tp.addedAt)
                    }
                )
            }
            put("trusted_peers", arr)
        }
        LierSyncNative.setSecurityConfigJson(obj.toString())
    }
}

class LierSyncService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var multicastLock: WifiManager.MulticastLock? = null
    private var clipboardManager: ClipboardManager? = null
    private var connectivityManager: ConnectivityManager? = null
    private var networkCallback: ConnectivityManager.NetworkCallback? = null
    private val mainHandler = Handler(Looper.getMainLooper())
    @Volatile
    private var suppressNextClipChange = false
    private val folderSnapshots = mutableMapOf<String, Map<String, Pair<Long, Long>>>()
    private val folderObservers = mutableMapOf<String, Pair<String, FileObserver>>()
    private val dirtyFolders = ConcurrentHashMap.newKeySet<String>()
    private val wakeChannel = Channel<Unit>(Channel.CONFLATED)

    private val clipListener = ClipboardManager.OnPrimaryClipChangedListener {
        if (suppressNextClipChange) {
            suppressNextClipChange = false
            return@OnPrimaryClipChangedListener
        }
        if (!LierSyncState.autoClipboard.value) return@OnPrimaryClipChangedListener
        readPrimaryClipboardImagePng()?.let { (w, h, png) ->
            pushImageToActivePeers(w, h, png)
            return@OnPrimaryClipChangedListener
        }
        val text = readPrimaryClipboardText() ?: return@OnPrimaryClipChangedListener
        pushTextToActivePeers(text)
    }

    override fun onCreate() {
        super.onCreate()
        val stagingInbox = File(cacheDir, "inbox_tmp").apply { mkdirs() }
        val deviceName = "${Build.MANUFACTURER} ${Build.MODEL}".trim()
        val rawInfo = LierSyncNative.initNode(filesDir.absolutePath, stagingInbox.absolutePath, deviceName)
        LierSyncState.initPersistence(filesDir)
        LierSyncState.pushSecurityToNative()
        LierSyncState.onLanguageUpdated = {
            mainHandler.post { startForegroundCompat() }
        }
        LierSyncState.onWakeNeeded = {
            wakeChannel.trySend(Unit)
        }
        startForegroundCompat()
        updateMulticastLock(LierSyncState.isUiVisible)

        val lanIps = detectLanIpv4Addresses()
        if (lanIps.isNotEmpty()) {
            LierSyncNative.setExtraLanIpsJson(JSONArray(lanIps).toString())
        }
        val parsed = LierSyncNative.parseNodeInfo(rawInfo)
        val info = parsed?.copy(localIps = (lanIps + parsed.localIps).distinct())
        LierSyncState.setNodeInfo(info)
        LierSyncState.setChannels(
            LierSyncNative.parseChannels(
                LierSyncNative.getChannelsJson(
                    LierSyncState.relayEndpoint.value,
                    LierSyncState.language.value
                )
            )
        )
        val lang = LierSyncState.language.value
        if (info != null) {
            LierSyncState.addLog(
                "${tr(lang, "Узел запущен", "Node started")}: ${info.deviceName} (${tr(lang, "порт", "port")} ${info.p2pPort})"
            )
        } else {
            LierSyncState.addLog("${tr(lang, "Ошибка запуска ядра", "Core startup error")}: $rawInfo")
        }

        clipboardManager = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
        clipboardManager?.addPrimaryClipChangedListener(clipListener)
        registerNetworkWatcher()

        LierSyncState.setBtDevices(BluetoothSyncManager.listPairedDevices(this))
        BluetoothSyncManager.startServer(
            context = this,
            stagingDir = stagingInbox,
            onClipboardText = { peer, text ->
                suppressNextClipChange = true
                mainHandler.post { writePrimaryClipboardText(text) }
                LierSyncState.addClipboardRecord("Получено", peer, text.take(80))
                LierSyncState.addLog("${tr(lang, "Буфер от", "Clipboard from")} $peer")
            },
            onClipboardImage = { peer, w, h, pngPath ->
                suppressNextClipChange = true
                mainHandler.post { writePrimaryClipboardImageFile(pngPath) }
                LierSyncState.addClipboardRecord("Получено", peer, "[${tr(lang, "Картинка", "Image")} ${w}x${h}]")
                LierSyncState.addLog("${tr(lang, "Картинка от", "Image from")} $peer (${w}x${h})")
            },
            onIncomingFile = { peer, fileName, relPath, savedPath, bytes ->
                val (savedDisplay, uriStr) = exportToPublicDownloads(savedPath, fileName, relPath)
                LierSyncState.addTransferRecord(fileName, peer, savedDisplay, uriStr, bytes, false)
                LierSyncState.addLog("${tr(lang, "Получен", "Received")} '$fileName' ($peer) -> $savedDisplay")
            }
        )

        scope.launch {
            var lastPowerSave: Boolean? = null
            var lastPeerRefreshMs = 0L
            var lastFallbackSyncMs = 0L

            while (isActive) {
                val activeUi = LierSyncState.isUiVisible
                val eco = LierSyncState.ecoBackground.value
                val wantPowerSave = !activeUi && eco
                if (lastPowerSave != wantPowerSave) {
                    lastPowerSave = wantPowerSave
                    LierSyncNative.setPowerSaveMode(wantPowerSave)
                }
                updateMulticastLock(activeUi)

                val now = System.currentTimeMillis()
                val peerIntervalMs = if (activeUi) 1500L else if (eco) 45_000L else 15_000L
                if (now - lastPeerRefreshMs >= peerIntervalMs) {
                    lastPeerRefreshMs = now
                    val peers = LierSyncNative.parsePeers(LierSyncNative.getPeersJson())
                    LierSyncState.setPeers(peers)
                }

                val events = LierSyncNative.parseEvents(LierSyncNative.pollEventsJson())
                for (ev in events) {
                    when (ev) {
                        is MobileEvent.IncomingTransferRequest -> {
                            LierSyncState.enqueueIncomingOffer(
                                PendingIncomingOffer(
                                    transferId = ev.transferId,
                                    fromPeer = ev.fromPeer,
                                    peerTrusted = ev.peerTrusted,
                                    medium = ev.medium,
                                    fileName = ev.fileName,
                                    relPath = ev.relPath,
                                    fileSize = ev.fileSize
                                )
                            )
                            if (!LierSyncState.isUiVisible) {
                                val l = LierSyncState.language.value
                                postFolderAlertNotification(
                                    ev.fromPeer,
                                    "${tr(l, "Запрос приёма", "Incoming request")}: ${ev.fileName}"
                                )
                            }
                        }
                        is MobileEvent.IncomingFile -> {
                            val l = LierSyncState.language.value
                            val (savedDisplay, uriStr) = exportToPublicDownloads(ev.savedPath, ev.fileName, ev.relPath)
                            LierSyncState.addTransferRecord(ev.fileName, ev.fromPeer, savedDisplay, uriStr, ev.bytes, false)
                            LierSyncState.addLog(
                                "${tr(l, "Получен", "Received")} '${ev.fileName}' (${ev.bytes} ${tr(l, "Б", "B")}) -> $savedDisplay"
                            )
                        }
                        is MobileEvent.ClipboardReceived -> {
                            val l = LierSyncState.language.value
                            suppressNextClipChange = true
                            writePrimaryClipboardText(ev.fullText)
                            LierSyncState.addClipboardRecord("Получено", ev.fromPeer, ev.preview)
                            LierSyncState.addLog("${tr(l, "Буфер от", "Clipboard from")} ${ev.fromPeer}: ${ev.preview}")
                        }
                        is MobileEvent.ClipboardImageReceived -> {
                            val l = LierSyncState.language.value
                            suppressNextClipChange = true
                            writePrimaryClipboardImageFile(ev.pngPath)
                            val label = "[${tr(l, "Картинка", "Image")} ${ev.width}x${ev.height}]"
                            LierSyncState.addClipboardRecord("Получено", ev.fromPeer, label)
                            LierSyncState.addLog("${tr(l, "Картинка буфера от", "Clipboard image from")} ${ev.fromPeer}: ${ev.width}x${ev.height}")
                        }
                        is MobileEvent.SyncActivity -> {
                            LierSyncState.addLog("[${ev.folderId}] ${ev.message}")
                            LierSyncState.setRemoteActivity("[${ev.folderId}] ${ev.message}")
                        }
                        is MobileEvent.TransferActivity -> {
                            val l = LierSyncState.language.value
                            val arrow = when (ev.direction) {
                                "in" -> tr(l, "Приём <-", "Receiving <-")
                                "out" -> tr(l, "Отдача ->", "Sending ->")
                                "del" -> tr(l, "Удалено", "Deleted")
                                "move" -> tr(l, "Перемещено", "Moved")
                                else -> ev.direction
                            }
                            val sizePart = if (ev.totalBytes > 0L) {
                                "${ev.bytes / 1024} / ${ev.totalBytes / 1024} KB"
                            } else if (ev.bytes > 0L) {
                                "${ev.bytes / 1024} KB"
                            } else ""
                            val banner = if (sizePart.isNotEmpty()) {
                                "${ev.peer}: $arrow ${ev.relPath} ($sizePart)"
                            } else {
                                "${ev.peer}: $arrow ${ev.relPath}"
                            }
                            LierSyncState.setRemoteActivity(banner)
                            if (ev.completed) {
                                LierSyncState.addLog(banner)
                            }
                        }
                        is MobileEvent.PeerPaired -> {
                            val l = LierSyncState.language.value
                            LierSyncState.addTrustedPeer(ev.peer)
                            LierSyncState.addLog("${tr(l, "Сопряжено устройство", "Paired device")}: ${ev.peer.deviceName}")
                        }
                        is MobileEvent.Error -> {
                            LierSyncState.addLog("${tr(LierSyncState.language.value, "Ошибка", "Error")}: ${ev.message}")
                        }
                    }
                }

                val folders = LierSyncState.sharedFolders.value
                syncFolderObservers(folders)

                val triggeredByFs = dirtyFolders.isNotEmpty()
                val fallbackIntervalMs = if (wantPowerSave) 60_000L else 15_000L
                val fallbackDue = folders.isNotEmpty() && (now - lastFallbackSyncMs >= fallbackIntervalMs)

                if (triggeredByFs || fallbackDue) {
                    if (triggeredByFs) {
                        // Brief debounce for burst file writes before hashing/syncing
                        delay(450L)
                    }
                    val dirtyCopy = dirtyFolders.toSet()
                    dirtyFolders.clear()
                    if (fallbackDue) {
                        lastFallbackSyncMs = System.currentTimeMillis()
                    }
                    val changedToCheck = if (fallbackDue) folders else folders.filter { it.id in dirtyCopy }
                    if (changedToCheck.isNotEmpty()) {
                        checkFolderChanges(changedToCheck)
                    }
                    val netOk = hasLocalOrRelayNetwork()
                    val toSync = if (fallbackDue) {
                        folders.filter { it.autoSync && (netOk || it.targetMode == "local") }
                    } else {
                        folders.filter { it.autoSync && it.id in dirtyCopy && (netOk || it.targetMode == "local") }
                    }
                    for (folder in toSync) {
                        val res = runFolderSyncWithSaf(applicationContext, folder)
                        val obj = runCatching { JSONObject(res) }.getOrNull()
                        if (obj?.optBoolean("ok") == true) {
                            val chunks = obj.optInt("chunks", 0)
                            if (chunks > 0) {
                                val l = LierSyncState.language.value
                                LierSyncState.addOrUpdateFolder(
                                    folder.copy(
                                        status = "${tr(l, "Авто-синхр.", "Auto-synced")} ($chunks)"
                                    )
                                )
                                LierSyncState.addLog(
                                    "[${folder.id}] ${tr(l, "Автосинхронизация", "Auto-sync")}: $chunks"
                                )
                                folderSnapshots[folder.id] = snapshotLocalDir(File(folder.dirPath))
                            }
                        }
                    }
                }

                val waitMs = if (activeUi) 1500L else if (eco) 6000L else 2500L
                withTimeoutOrNull(waitMs) {
                    wakeChannel.receive()
                }
            }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_PULL_CLIPBOARD -> pullClipboardInBackground()
            ACTION_PUSH_CLIPBOARD -> pushClipboardInBackground()
        }
        return START_STICKY
    }

    override fun onDestroy() {
        LierSyncState.onWakeNeeded = null
        LierSyncState.onLanguageUpdated = null
        clipboardManager?.removePrimaryClipChangedListener(clipListener)
        unregisterNetworkWatcher()
        stopAllFolderObservers()
        BluetoothSyncManager.stopServer()
        updateMulticastLock(false)
        scope.cancel()
        super.onDestroy()
    }

    private fun registerNetworkWatcher() {
        runCatching {
            val cm = getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return
            connectivityManager = cm
            val cb = object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) {
                    refreshNetworkAddresses()
                }

                override fun onLinkPropertiesChanged(network: Network, linkProperties: android.net.LinkProperties) {
                    refreshNetworkAddresses()
                }

                override fun onLost(network: Network) {
                    refreshNetworkAddresses()
                }
            }
            networkCallback = cb
            val req = NetworkRequest.Builder()
                .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .build()
            cm.registerNetworkCallback(req, cb)
        }
    }

    private fun unregisterNetworkWatcher() {
        runCatching {
            val cb = networkCallback ?: return
            connectivityManager?.unregisterNetworkCallback(cb)
            networkCallback = null
        }
    }

    private fun refreshNetworkAddresses() {
        scope.launch {
            val lanIps = detectLanIpv4Addresses()
            LierSyncNative.setExtraLanIpsJson(JSONArray(lanIps).toString())
            val curr = LierSyncState.nodeInfo.value
            if (curr != null) {
                LierSyncState.setNodeInfo(curr.copy(localIps = lanIps.ifEmpty { curr.localIps }))
            }
            if (lanIps.isNotEmpty()) {
                LierSyncNative.triggerDiscovery()
                wakeChannel.trySend(Unit)
            }
        }
    }

    private fun hasLocalOrRelayNetwork(): Boolean {
        if (LierSyncState.relayEndpoint.value.isNotBlank()) return true
        if (LierSyncState.peers.value.isNotEmpty()) return true
        if (LierSyncState.targetAddr.value.startsWith("127.0.0.1")) return true
        val cm = connectivityManager ?: (getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager)
        val active = cm?.activeNetwork ?: return true
        val caps = cm.getNetworkCapabilities(active) ?: return true
        return caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) ||
            caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
    }

    private fun syncFolderObservers(folders: List<MobileSharedFolder>) {
        val activeIds = folders.map { it.id }.toSet()
        val toRemove = folderObservers.keys.filter { it !in activeIds }
        for (id in toRemove) {
            folderObservers.remove(id)?.second?.stopWatching()
        }
        for (folder in folders) {
            val existing = folderObservers[folder.id]
            if (existing != null && existing.first == folder.dirPath) continue
            existing?.second?.stopWatching()
            val dir = File(folder.dirPath).apply { mkdirs() }
            val mask = FileObserver.CLOSE_WRITE or FileObserver.CREATE or
                FileObserver.DELETE or FileObserver.MOVED_FROM or FileObserver.MOVED_TO
            val fid = folder.id
            val observer = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                object : FileObserver(dir, mask) {
                    override fun onEvent(event: Int, path: String?) {
                        if (path != null && (path.contains(".sync-conflict-") || path.contains(".liersync_part") || path.startsWith(".liersync"))) return
                        if (path != null && LierSyncNative.isPathSuppressed(File(dir, path).absolutePath)) return
                        dirtyFolders.add(fid)
                        wakeChannel.trySend(Unit)
                    }
                }
            } else {
                @Suppress("DEPRECATION")
                object : FileObserver(dir.absolutePath, mask) {
                    override fun onEvent(event: Int, path: String?) {
                        if (path != null && (path.contains(".sync-conflict-") || path.contains(".liersync_part") || path.startsWith(".liersync"))) return
                        if (path != null && LierSyncNative.isPathSuppressed(File(dir, path).absolutePath)) return
                        dirtyFolders.add(fid)
                        wakeChannel.trySend(Unit)
                    }
                }
            }
            runCatching { observer.startWatching() }
            folderObservers[fid] = folder.dirPath to observer
        }
    }

    private fun stopAllFolderObservers() {
        for ((_, pair) in folderObservers) {
            runCatching { pair.second.stopWatching() }
        }
        folderObservers.clear()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun pushClipboardInBackground() {
        val l = LierSyncState.language.value
        val text = readPrimaryClipboardText()
        if (text.isNullOrEmpty()) {
            showToast(tr(l, "Буфер пуст или заблокирован системой", "Clipboard is empty or restricted"))
            return
        }
        pushTextManual(this, text)
    }

    private fun pullClipboardInBackground() {
        val l = LierSyncState.language.value
        val targets = activeTargetAddrs()
        if (targets.isEmpty()) {
            showToast(tr(l, "Нет активного устройства для получения буфера", "No active peer to pull clipboard from"))
            return
        }
        scope.launch {
            var pulled = false
            var lastError = ""
            for (addr in targets) {
                val raw = LierSyncNative.pullClipboardJson(addr)
                val obj = runCatching { JSONObject(raw) }.getOrNull()
                if (obj?.optBoolean("ok") == true) {
                    val kind = obj.optString("kind", "text")
                    val sender = obj.optString("sender_name", addr)
                    if (kind == "image") {
                        val pngPath = obj.optString("png_path")
                        val w = obj.optInt("width", 0)
                        val h = obj.optInt("height", 0)
                        if (pngPath.isNotBlank()) {
                            suppressNextClipChange = true
                            mainHandler.post {
                                writePrimaryClipboardImageFile(pngPath)
                                Toast.makeText(
                                    this@LierSyncService,
                                    "${tr(l, "Картинка скопирована от", "Image copied from")} $sender",
                                    Toast.LENGTH_SHORT
                                ).show()
                            }
                            LierSyncState.addClipboardRecord("Получено", sender, "[${tr(l, "Картинка", "Image")} ${w}x${h}]")
                            LierSyncState.addLog("${tr(l, "Картинка получена от", "Image pulled from")} $sender (${w}x${h})")
                            pulled = true
                            break
                        }
                    } else {
                        val text = obj.optString("text")
                        if (text.isNotEmpty()) {
                            suppressNextClipChange = true
                            mainHandler.post {
                                writePrimaryClipboardText(text)
                                Toast.makeText(
                                    this@LierSyncService,
                                    "${tr(l, "Буфер скопирован от", "Clipboard copied from")} $sender",
                                    Toast.LENGTH_SHORT
                                ).show()
                            }
                            LierSyncState.addClipboardRecord("Получено", sender, text.take(80))
                            LierSyncState.addLog("${tr(l, "Буфер получен от", "Clipboard pulled from")} $sender")
                            pulled = true
                            break
                        }
                    }
                } else {
                    lastError = obj?.optString("error") ?: raw
                }
            }
            if (!pulled && lastError.isNotEmpty()) {
                LierSyncState.addLog("${tr(l, "Не удалось получить буфер", "Failed to pull clipboard")}: $lastError")
                showToast(lastError)
            } else if (!pulled) {
                showToast(tr(l, "Буфер на удалённом устройстве пуст", "Remote clipboard is empty"))
            }
        }
    }

    private fun showToast(message: String) {
        mainHandler.post {
            Toast.makeText(this@LierSyncService, message, Toast.LENGTH_SHORT).show()
        }
    }

    private fun snapshotLocalDir(root: File): Map<String, Pair<Long, Long>> {
        val map = linkedMapOf<String, Pair<Long, Long>>()
        if (!root.exists()) return map
        root.walkTopDown().filter { it.isFile }.forEach { f ->
            val rel = f.relativeTo(root).path.replace('\\', '/')
            if (!rel.contains(".sync-conflict-") && !rel.startsWith(".liersync")) {
                map[rel] = f.length() to (f.lastModified() / 1000L)
            }
        }
        return map
    }

    private fun checkFolderChanges(folders: List<MobileSharedFolder>) {
        val l = LierSyncState.language.value
        for (folder in folders) {
            val safUri = folder.safTreeUri?.let { runCatching { Uri.parse(it) }.getOrNull() }
            val localDir = File(folder.dirPath)
            if (safUri != null && folder.directionCode != "receive_only") {
                mirrorSafToLocal(applicationContext, safUri, localDir)
            }
            val curr = snapshotLocalDir(localDir)
            val prev = folderSnapshots[folder.id]
            if (prev == null) {
                folderSnapshots[folder.id] = curr
                continue
            }
            if (curr == prev) continue
            val added = curr.keys.filter { it !in prev }
            val modified = curr.keys.filter { it in prev && curr[it] != prev[it] }
            val removed = prev.keys.filter { it !in curr }
            folderSnapshots[folder.id] = curr

            val parts = buildList {
                if (added.isNotEmpty()) add("+${added.size} ${tr(l, "добавл.", "added")}")
                if (modified.isNotEmpty()) add("~${modified.size} ${tr(l, "измен.", "modified")}")
                if (removed.isNotEmpty()) add("-${removed.size} ${tr(l, "удал.", "deleted")}")
            }
            if (parts.isEmpty()) continue
            val sample = (removed + modified + added).firstOrNull().orEmpty()
            val summary = if (sample.isNotEmpty()) "${parts.joinToString(", ")} ($sample)" else parts.joinToString(", ")

            LierSyncState.addOrUpdateFolder(
                folder.copy(status = "${tr(l, "Изменено", "Changed")}: $summary")
            )
            LierSyncState.addLog("[${folder.id}] ${tr(l, "Обнаружены изменения", "Folder changed")}: $summary")
            postFolderAlertNotification(folder.id, summary)
        }
    }

    private fun postFolderAlertNotification(folderId: String, summary: String) {
        val l = LierSyncState.language.value
        val alertChannelId = "liersync_alerts"
        val mgr = getSystemService(NotificationManager::class.java) ?: return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            mgr.createNotificationChannel(
                NotificationChannel(
                    alertChannelId,
                    tr(l, "Изменения в папках LierSync", "LierSync Folder Changes"),
                    NotificationManager.IMPORTANCE_DEFAULT
                )
            )
        }
        val openAppIntent = PendingIntent.getActivity(
            this,
            105,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
        val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            Notification.Builder(this, alertChannelId)
        } else {
            @Suppress("DEPRECATION")
            Notification.Builder(this)
        }
        val notif = builder
            .setContentTitle("${tr(l, "Папка", "Folder")} \"$folderId\"")
            .setContentText(summary)
            .setSmallIcon(android.R.drawable.stat_notify_sync)
            .setAutoCancel(true)
            .setContentIntent(openAppIntent)
            .build()
        mgr.notify(200 + (folderId.hashCode() and 0x7F), notif)
    }

    private fun exportToPublicDownloads(
        srcPath: String,
        fileName: String,
        relPath: String?
    ): Pair<String, String?> {
        val srcFile = File(srcPath)
        if (!srcFile.exists()) return "Download/LierSync/$fileName" to null

        val subDir = relPath
            ?.replace('\\', '/')
            ?.substringBeforeLast('/', "")
            ?.trim('/')
            .orEmpty()

        val relativeDownloadPath = if (subDir.isNotEmpty()) {
            "${Environment.DIRECTORY_DOWNLOADS}/LierSync/$subDir"
        } else {
            "${Environment.DIRECTORY_DOWNLOADS}/LierSync"
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val savedUri = runCatching {
                val ext = fileName.substringAfterLast('.', "").lowercase(Locale.ROOT)
                val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)
                    ?: "application/octet-stream"
                val values = ContentValues().apply {
                    put(MediaStore.Downloads.DISPLAY_NAME, fileName)
                    put(MediaStore.Downloads.MIME_TYPE, mime)
                    put(MediaStore.Downloads.RELATIVE_PATH, relativeDownloadPath)
                    put(MediaStore.Downloads.IS_PENDING, 1)
                }
                val resolver = contentResolver
                val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                    ?: return@runCatching null
                resolver.openOutputStream(uri)?.use { out ->
                    srcFile.inputStream().use { input -> input.copyTo(out) }
                }
                values.clear()
                values.put(MediaStore.Downloads.IS_PENDING, 0)
                resolver.update(uri, values, null, null)
                srcFile.delete()
                uri
            }.getOrNull()

            if (savedUri != null) {
                return "$relativeDownloadPath/$fileName" to savedUri.toString()
            }
        }

        @Suppress("DEPRECATION")
        val publicDir = File(
            Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
            if (subDir.isNotEmpty()) "LierSync/$subDir" else "LierSync"
        ).apply { mkdirs() }
        val destFile = uniqueTargetFile(publicDir, fileName)
        runCatching {
            srcFile.copyTo(destFile, overwrite = true)
            srcFile.delete()
        }
        return "Download/LierSync/${if (subDir.isNotEmpty()) "$subDir/" else ""}${destFile.name}" to Uri.fromFile(destFile).toString()
    }

    private fun uniqueTargetFile(dir: File, name: String): File {
        val candidate = File(dir, name)
        if (!candidate.exists()) return candidate
        val dot = name.lastIndexOf('.')
        val stem = if (dot > 0) name.substring(0, dot) else name
        val ext = if (dot > 0) name.substring(dot) else ""
        for (i in 1..999) {
            val f = File(dir, "${stem}_$i$ext")
            if (!f.exists()) return f
        }
        return candidate
    }

    private fun readPrimaryClipboardText(): String? {
        val clip = clipboardManager?.primaryClip ?: return null
        if (clip.itemCount == 0) return null
        return clip.getItemAt(0).coerceToText(this)?.toString()?.takeIf { it.isNotEmpty() }
    }

    private fun readPrimaryClipboardImagePng(): Triple<Int, Int, ByteArray>? {
        return readClipboardImagePngFromContext(this, clipboardManager)
    }

    private fun writePrimaryClipboardText(text: String) {
        val clip = ClipData.newPlainText("LierSync", text)
        clipboardManager?.setPrimaryClip(clip)
    }

    private fun writePrimaryClipboardImageFile(pngPath: String) {
        runCatching {
            val file = File(pngPath)
            if (!file.exists()) return
            val uri = FileProvider.getUriForFile(this, "${packageName}.fileprovider", file)
            val clip = ClipData.newUri(contentResolver, "LierSync Image", uri)
            clipboardManager?.setPrimaryClip(clip)
        }
    }

    private fun detectLanIpv4Addresses(): List<String> = runCatching {
        val result = mutableListOf<String>()
        val ifaces = java.net.NetworkInterface.getNetworkInterfaces() ?: return@runCatching emptyList()
        for (iface in ifaces) {
            if (!iface.isUp || iface.isLoopback) continue
            val name = iface.name.lowercase(Locale.ROOT)
            if (name.startsWith("rmnet") || name.startsWith("ccmni") || name.startsWith("tun")) continue
            for (addr in iface.inetAddresses) {
                if (addr is java.net.Inet4Address && !addr.isLoopbackAddress) {
                    val host = addr.hostAddress ?: continue
                    if (host.startsWith("192.168.")) {
                        result.add(0, host)
                    } else if (addr.isSiteLocalAddress) {
                        result.add(host)
                    }
                }
            }
        }
        result.distinct()
    }.getOrDefault(emptyList())

    private fun updateMulticastLock(needLock: Boolean) {
        runCatching {
            if (needLock) {
                if (multicastLock == null) {
                    val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
                    multicastLock = wifi?.createMulticastLock("LierSyncMulticast")?.apply {
                        setReferenceCounted(false)
                    }
                }
                if (multicastLock?.isHeld == false) {
                    multicastLock?.acquire()
                }
            } else {
                if (multicastLock?.isHeld == true) {
                    multicastLock?.release()
                }
            }
        }
    }

    private fun startForegroundCompat() {
        val channelId = "liersync_service"
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val mgr = getSystemService(NotificationManager::class.java)
            mgr.createNotificationChannel(
                NotificationChannel(channelId, "LierSync", NotificationManager.IMPORTANCE_LOW)
            )
        }
        val openAppIntent = PendingIntent.getActivity(
            this,
            100,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
        val pushClipIntent = PendingIntent.getActivity(
            this,
            102,
            Intent(this, ClipboardSyncActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION)
            },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
        val pullClipIntent = PendingIntent.getService(
            this,
            103,
            Intent(this, LierSyncService::class.java).apply {
                action = ACTION_PULL_CLIPBOARD
            },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )

        val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            Notification.Builder(this, channelId)
        } else {
            @Suppress("DEPRECATION")
            Notification.Builder(this)
        }

        val l = LierSyncState.language.value
        val notification = builder
            .setContentTitle(tr(l, "LierSync активен", "LierSync active"))
            .setContentText(tr(l, "Буфер обмена и приём файлов в фоне", "Clipboard and file receiver in background"))
            .setSmallIcon(android.R.drawable.stat_sys_upload_done)
            .setLargeIcon(BitmapFactory.decodeResource(resources, org.larevole.liersync.R.drawable.ic_logo))
            .setContentIntent(openAppIntent)
            .addAction(
                Notification.Action.Builder(null, tr(l, "Отправить буфер", "Send clipboard"), pushClipIntent).build()
            )
            .addAction(
                Notification.Action.Builder(null, tr(l, "Получить буфер", "Pull clipboard"), pullClipIntent).build()
            )
            .build()

        startForeground(101, notification)
    }

    companion object {
        const val ACTION_PULL_CLIPBOARD = "org.larevole.liersync.ACTION_PULL_CLIPBOARD"
        const val ACTION_PUSH_CLIPBOARD = "org.larevole.liersync.ACTION_PUSH_CLIPBOARD"

        fun activeTargetAddrs(): List<String> {
            val discovered = LierSyncState.peers.value.map { it.addr }
            return discovered.ifEmpty {
                listOfNotNull(LierSyncState.targetAddr.value.trim().takeIf { it.isNotEmpty() })
            }
        }

        fun sendBatchAsync(paths: List<String>, targetAddr: String) {
            sendQuickModeAsync(
                context = null,
                mode = "peer",
                target = targetAddr,
                ftpConfigJson = "{}",
                paths = paths,
                displayTarget = targetAddr
            )
        }

        fun sendQuickModeAsync(
            context: Context?,
            mode: String,
            target: String,
            ftpConfigJson: String,
            paths: List<String>,
            displayTarget: String
        ) {
            val l = LierSyncState.language.value
            CoroutineScope(Dispatchers.IO).launch {
                if (mode == "bluetooth" && context != null) {
                    BluetoothSyncManager.sendFiles(context, target, paths)
                        .onSuccess { count ->
                            for (p in paths) {
                                val f = File(p)
                                LierSyncState.addTransferRecord(
                                    fileName = f.name,
                                    peer = displayTarget,
                                    displayPath = p,
                                    contentUri = null,
                                    bytes = f.length(),
                                    isSent = true
                                )
                            }
                            LierSyncState.addLog("${tr(l, "Отправлено по Bluetooth", "Sent via Bluetooth")}: $count -> $displayTarget")
                            showToastGlobal(context, "${tr(l, "Отправлено", "Sent")}: $count")
                        }
                        .onFailure { err ->
                            LierSyncState.addLog("BT: ${err.message}")
                            showToastGlobal(context, err.message ?: "Bluetooth error")
                        }
                    return@launch
                }

                val jsonArr = JSONArray(paths).toString()
                val res = LierSyncNative.sendQuickModeJson(mode, target, ftpConfigJson, jsonArr)
                val obj = runCatching { JSONObject(res) }.getOrNull()
                if (obj?.optBoolean("ok") == true) {
                    val count = obj.optInt("sent_files", paths.size)
                    for (p in paths) {
                        val f = File(p)
                        LierSyncState.addTransferRecord(
                            fileName = f.name,
                            peer = displayTarget,
                            displayPath = p,
                            contentUri = null,
                            bytes = f.length(),
                            isSent = true
                        )
                    }
                    val msg = "${tr(l, "Отправлено файлов", "Sent files")}: $count -> $displayTarget"
                    LierSyncState.addLog(msg)
                    context?.let { showToastGlobal(it, msg) }
                } else {
                    val errMsg = "${tr(l, "Ошибка отправки", "Send error")}: ${obj?.optString("error") ?: res}"
                    LierSyncState.addLog(errMsg)
                    context?.let { showToastGlobal(it, errMsg) }
                }
            }
        }

        fun pullQuickModeAsync(
            context: Context,
            mode: String,
            target: String,
            ftpConfigJson: String,
            displayTarget: String
        ) {
            val l = LierSyncState.language.value
            CoroutineScope(Dispatchers.IO).launch {
                val staging = File(context.cacheDir, "pull_tmp_${System.nanoTime()}").apply { mkdirs() }
                val res = LierSyncNative.pullQuickModeJson(mode, target, ftpConfigJson, staging.absolutePath)
                val obj = runCatching { JSONObject(res) }.getOrNull()
                if (obj?.optBoolean("ok") == true) {
                    val arr = obj.optJSONArray("files") ?: JSONArray()
                    for (i in 0 until arr.length()) {
                        val item = arr.optJSONObject(i) ?: continue
                        val rel = item.optString("rel_path")
                        val saved = item.optString("saved_path")
                        val bytes = item.optLong("bytes", 0L)
                        val fname = File(saved).name
                        val (savedDisplay, uriStr) = exportFileToDownloads(context, saved, fname, rel)
                        LierSyncState.addTransferRecord(
                            fileName = fname,
                            peer = displayTarget,
                            displayPath = savedDisplay,
                            contentUri = uriStr,
                            bytes = bytes,
                            isSent = false
                        )
                    }
                    runCatching { staging.deleteRecursively() }
                    val msg = "${tr(l, "Получено файлов", "Pulled files")}: ${arr.length()} <- $displayTarget"
                    LierSyncState.addLog(msg)
                    showToastGlobal(context, msg)
                } else {
                    runCatching { staging.deleteRecursively() }
                    val errMsg = "${tr(l, "Ошибка получения", "Pull error")}: ${obj?.optString("error") ?: res}"
                    LierSyncState.addLog(errMsg)
                    showToastGlobal(context, errMsg)
                }
            }
        }

        private fun exportFileToDownloads(
            context: Context,
            srcPath: String,
            fileName: String,
            relPath: String?
        ): Pair<String, String?> {
            val srcFile = File(srcPath)
            if (!srcFile.exists()) return "Download/LierSync/$fileName" to null
            val subDir = relPath?.replace('\\', '/')?.substringBeforeLast('/', "")?.trim('/').orEmpty()
            val relativeDownloadPath = if (subDir.isNotEmpty()) {
                "${Environment.DIRECTORY_DOWNLOADS}/LierSync/$subDir"
            } else {
                "${Environment.DIRECTORY_DOWNLOADS}/LierSync"
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                val savedUri = runCatching {
                    val ext = fileName.substringAfterLast('.', "").lowercase(Locale.ROOT)
                    val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "application/octet-stream"
                    val values = ContentValues().apply {
                        put(MediaStore.Downloads.DISPLAY_NAME, fileName)
                        put(MediaStore.Downloads.MIME_TYPE, mime)
                        put(MediaStore.Downloads.RELATIVE_PATH, relativeDownloadPath)
                        put(MediaStore.Downloads.IS_PENDING, 1)
                    }
                    val resolver = context.contentResolver
                    val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values) ?: return@runCatching null
                    resolver.openOutputStream(uri)?.use { out ->
                        srcFile.inputStream().use { input -> input.copyTo(out) }
                    }
                    values.clear()
                    values.put(MediaStore.Downloads.IS_PENDING, 0)
                    resolver.update(uri, values, null, null)
                    srcFile.delete()
                    uri
                }.getOrNull()
                if (savedUri != null) {
                    return "$relativeDownloadPath/$fileName" to savedUri.toString()
                }
            }
            @Suppress("DEPRECATION")
            val publicDir = File(
                Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
                if (subDir.isNotEmpty()) "LierSync/$subDir" else "LierSync"
            ).apply { mkdirs() }
            val destFile = File(publicDir, fileName)
            runCatching {
                srcFile.copyTo(destFile, overwrite = true)
                srcFile.delete()
            }
            return "Download/LierSync/${if (subDir.isNotEmpty()) "$subDir/" else ""}${destFile.name}" to Uri.fromFile(destFile).toString()
        }

        fun showToastGlobal(context: Context, message: String) {
            Handler(Looper.getMainLooper()).post {
                Toast.makeText(context.applicationContext, message, Toast.LENGTH_SHORT).show()
            }
        }

        fun pushTextToActivePeers(text: String) {
            val targets = activeTargetAddrs()
            if (targets.isEmpty()) return
            CoroutineScope(Dispatchers.IO).launch {
                for (addr in targets) {
                    val res = LierSyncNative.pushClipboardJson(addr, text, false)
                    val obj = runCatching { JSONObject(res) }.getOrNull()
                    if (obj?.optBoolean("ok") == true && obj.optString("skipped").isEmpty()) {
                        LierSyncState.addClipboardRecord("Отправлено", addr, text.take(80))
                    }
                }
            }
        }

        fun pushTextManual(context: Context, text: String, preferredAddr: String? = null) {
            val l = LierSyncState.language.value
            val targets = buildList {
                addAll(activeTargetAddrs())
                val pref = preferredAddr?.trim().orEmpty()
                if (pref.isNotEmpty() && pref !in this) add(pref)
            }
            if (targets.isEmpty()) {
                val msg = tr(l, "Нет активного устройства для отправки буфера", "No active peer for clipboard push")
                LierSyncState.addLog(msg)
                showToastGlobal(context, msg)
                return
            }
            CoroutineScope(Dispatchers.IO).launch {
                var sentAny = false
                var lastErr = ""
                for (addr in targets) {
                    val res = LierSyncNative.pushClipboardJson(addr, text, true)
                    val obj = runCatching { JSONObject(res) }.getOrNull()
                    if (obj?.optBoolean("ok") == true) {
                        LierSyncState.addClipboardRecord("Отправлено", addr, text.take(80))
                        LierSyncState.addLog("${tr(l, "Буфер отправлен на", "Clipboard sent to")} $addr")
                        sentAny = true
                    } else {
                        lastErr = obj?.optString("error") ?: res
                        LierSyncState.addLog("${tr(l, "Ошибка буфера", "Clipboard error")} ($addr): $lastErr")
                    }
                }
                if (sentAny) {
                    showToastGlobal(context, tr(l, "Буфер отправлен", "Clipboard sent"))
                } else if (lastErr.isNotEmpty()) {
                    showToastGlobal(context, lastErr)
                }
            }
        }

        /**
         * Resolves a document tree URI picked via OpenDocumentTree to a direct storage path if writable,
         * otherwise returns a local mirror path paired with the persistable SAF URI string.
         */
        fun resolvePickedFolder(context: Context, treeUri: Uri, folderId: String): Pair<String, String?> {
            val docId = runCatching { DocumentsContract.getTreeDocumentId(treeUri) }.getOrNull().orEmpty()
            val candidate: File? = when {
                docId.startsWith("primary:") -> {
                    val rel = docId.removePrefix("primary:").trimStart('/')
                    @Suppress("DEPRECATION")
                    if (rel.isEmpty()) Environment.getExternalStorageDirectory()
                    else File(Environment.getExternalStorageDirectory(), rel)
                }
                docId.startsWith("raw:") -> File(docId.removePrefix("raw:"))
                else -> null
            }
            if (candidate != null) {
                val listed = runCatching { candidate.listFiles() }.getOrNull()
                val canDirect = (candidate.exists() || candidate.mkdirs()) &&
                    candidate.canRead() &&
                    candidate.canWrite() &&
                    listed != null
                if (canDirect) {
                    return candidate.absolutePath to null
                }
            }
            val mirrorDir = File(context.filesDir, "LierSync_SAF/${folderId.ifBlank { "default" }}").apply {
                mkdirs()
            }
            if (treeUri.toString().isNotBlank()) {
                mirrorSafToLocal(context, treeUri, mirrorDir)
            }
            return mirrorDir.absolutePath to treeUri.toString()
        }

        /**
         * Syncs a shared folder through Rust, mirroring to/from its SAF tree URI before and after when present.
         */
        fun runFolderSyncWithSaf(context: Context, folder: MobileSharedFolder): String {
            val safUri = folder.safTreeUri?.let { runCatching { Uri.parse(it) }.getOrNull() }
            val localDir = File(folder.dirPath).apply { mkdirs() }
            if (safUri != null && folder.directionCode != "receive_only") {
                mirrorSafToLocal(context, safUri, localDir)
            }
            val rightSafUri = if (folder.targetMode == "local") {
                folder.localTargetSafUri?.let { runCatching { Uri.parse(it) }.getOrNull() }
            } else null
            if (rightSafUri != null && folder.localTargetPath.isNotBlank() && folder.directionCode != "send_only") {
                mirrorSafToLocal(context, rightSafUri, File(folder.localTargetPath).apply { mkdirs() })
            }

            val targetStr = if (folder.targetMode == "local") folder.localTargetPath else folder.remoteAddr
            val res = LierSyncNative.syncSharedFolderEndpointJson(
                mode = folder.targetMode,
                folderId = folder.id,
                dirPath = folder.dirPath,
                target = targetStr,
                ftpConfigJson = folder.toFtpConfigJson(),
                directionCode = folder.directionCode,
                conflictPolicy = folder.conflictPolicy,
                legacyPolicy = folder.legacyPolicy
            )
            val obj = runCatching { JSONObject(res) }.getOrNull()
            if (safUri != null && obj?.optBoolean("ok") == true && folder.directionCode != "send_only") {
                mirrorLocalToSaf(context, localDir, safUri)
            }
            if (rightSafUri != null && obj?.optBoolean("ok") == true && folder.localTargetPath.isNotBlank() && folder.directionCode != "receive_only") {
                mirrorLocalToSaf(context, File(folder.localTargetPath), rightSafUri)
            }
            return res
        }

        fun runFolderCompareWithSaf(context: Context, folder: MobileSharedFolder): String {
            val safUri = folder.safTreeUri?.let { runCatching { Uri.parse(it) }.getOrNull() }
            val localDir = File(folder.dirPath).apply { mkdirs() }
            if (safUri != null && folder.directionCode != "receive_only") {
                mirrorSafToLocal(context, safUri, localDir)
            }
            val rightSafUri = if (folder.targetMode == "local") {
                folder.localTargetSafUri?.let { runCatching { Uri.parse(it) }.getOrNull() }
            } else null
            if (rightSafUri != null && folder.localTargetPath.isNotBlank()) {
                mirrorSafToLocal(context, rightSafUri, File(folder.localTargetPath).apply { mkdirs() })
            }
            val targetStr = if (folder.targetMode == "local") folder.localTargetPath else folder.remoteAddr
            return LierSyncNative.compareSharedFolderEndpointJson(
                mode = folder.targetMode,
                folderId = folder.id,
                dirPath = folder.dirPath,
                target = targetStr,
                ftpConfigJson = folder.toFtpConfigJson(),
                directionCode = folder.directionCode,
                conflictPolicy = folder.conflictPolicy,
                legacyPolicy = folder.legacyPolicy
            )
        }

        private data class SafEntryMeta(
            val safSize: Long,
            val safMtimeMs: Long,
            val localMtimeMs: Long
        )

        private const val SAF_META_FILE = ".liersync-saf-meta.json"

        private fun loadSafMeta(localRoot: File): MutableMap<String, SafEntryMeta> {
            val map = ConcurrentHashMap<String, SafEntryMeta>()
            val f = File(localRoot, SAF_META_FILE)
            if (!f.isFile) return map
            runCatching {
                val obj = JSONObject(f.readText())
                val keys = obj.keys()
                while (keys.hasNext()) {
                    val k = keys.next()
                    val v = obj.optJSONObject(k) ?: continue
                    map[k] = SafEntryMeta(
                        safSize = v.optLong("s"),
                        safMtimeMs = v.optLong("sm"),
                        localMtimeMs = v.optLong("lm")
                    )
                }
            }
            return map
        }

        private fun saveSafMeta(localRoot: File, map: Map<String, SafEntryMeta>) {
            runCatching {
                val obj = JSONObject()
                for ((k, v) in map) {
                    obj.put(
                        k,
                        JSONObject().apply {
                            put("s", v.safSize)
                            put("sm", v.safMtimeMs)
                            put("lm", v.localMtimeMs)
                        }
                    )
                }
                val tmp = File(localRoot, "$SAF_META_FILE.liersync_part")
                tmp.writeText(obj.toString())
                val target = File(localRoot, SAF_META_FILE)
                if (target.exists()) target.delete()
                tmp.renameTo(target)
            }
        }

        private fun querySafDocMeta(context: Context, docUri: Uri): Pair<Long, Long>? {
            val proj = arrayOf(
                DocumentsContract.Document.COLUMN_SIZE,
                DocumentsContract.Document.COLUMN_LAST_MODIFIED
            )
            return runCatching {
                context.contentResolver.query(docUri, proj, null, null, null)?.use { c ->
                    if (c.moveToFirst()) {
                        val sIdx = c.getColumnIndex(DocumentsContract.Document.COLUMN_SIZE)
                        val mIdx = c.getColumnIndex(DocumentsContract.Document.COLUMN_LAST_MODIFIED)
                        val sz = if (sIdx >= 0) c.getLong(sIdx) else -1L
                        val md = if (mIdx >= 0) c.getLong(mIdx) else 0L
                        sz to md
                    } else null
                }
            }.getOrNull()
        }

        private data class SafCopyInTask(
            val fileUri: Uri,
            val target: File,
            val relPath: String,
            val safSize: Long,
            val safMod: Long
        )

        private data class SafWriteOutTask(
            val entry: File,
            val destUri: Uri,
            val relPath: String
        )

        @OptIn(ExperimentalCoroutinesApi::class)
        private val safPool = Dispatchers.IO.limitedParallelism(3)

        fun mirrorSafToLocal(context: Context, treeUri: Uri, localRoot: File) {
            runCatching {
                val rootDocId = DocumentsContract.getTreeDocumentId(treeUri)
                val metaMap = loadSafMeta(localRoot)
                val tasks = mutableListOf<SafCopyInTask>()
                collectSafDirToLocal(context, treeUri, rootDocId, localRoot, "", metaMap, tasks)
                if (tasks.isNotEmpty()) {
                    runBlocking(safPool) {
                        tasks.map { task ->
                            async {
                                val part = File(task.target.parentFile, "${task.target.name}.liersync_part")
                                val copiedOk = runCatching {
                                    context.contentResolver.openInputStream(task.fileUri)?.use { input ->
                                        part.outputStream().buffered(256 * 1024).use { out ->
                                            input.copyTo(out, 256 * 1024)
                                        }
                                        true
                                    } ?: false
                                }.getOrDefault(false)
                                if (copiedOk) {
                                    if (task.target.exists()) task.target.delete()
                                    part.renameTo(task.target)
                                    if (task.safMod > 0L) {
                                        task.target.setLastModified(task.safMod)
                                    }
                                    metaMap[task.relPath] = SafEntryMeta(
                                        safSize = if (task.safSize >= 0) task.safSize else task.target.length(),
                                        safMtimeMs = task.safMod,
                                        localMtimeMs = task.target.lastModified()
                                    )
                                } else {
                                    part.delete()
                                }
                            }
                        }.awaitAll()
                    }
                    saveSafMeta(localRoot, metaMap)
                }
            }
        }

        private fun collectSafDirToLocal(
            context: Context,
            treeUri: Uri,
            parentDocId: String,
            localDir: File,
            relPrefix: String,
            metaMap: Map<String, SafEntryMeta>,
            tasks: MutableList<SafCopyInTask>
        ) {
            localDir.mkdirs()
            val childrenUri = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, parentDocId)
            val projection = arrayOf(
                DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                DocumentsContract.Document.COLUMN_MIME_TYPE,
                DocumentsContract.Document.COLUMN_LAST_MODIFIED,
                DocumentsContract.Document.COLUMN_SIZE
            )
            context.contentResolver.query(childrenUri, projection, null, null, null)?.use { cursor ->
                val idIdx = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_DOCUMENT_ID)
                val nameIdx = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_DISPLAY_NAME)
                val mimeIdx = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_MIME_TYPE)
                val modIdx = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_LAST_MODIFIED)
                val sizeIdx = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_SIZE)
                while (cursor.moveToNext()) {
                    val docId = if (idIdx >= 0) cursor.getString(idIdx) else continue
                    val name = if (nameIdx >= 0) cursor.getString(nameIdx) else continue
                    if (name.startsWith(".liersync") || name.contains(".liersync_part") || name.isBlank()) continue
                    val mime = if (mimeIdx >= 0) cursor.getString(mimeIdx) else ""
                    val relPath = if (relPrefix.isEmpty()) name else "$relPrefix/$name"
                    if (mime == DocumentsContract.Document.MIME_TYPE_DIR) {
                        collectSafDirToLocal(context, treeUri, docId, File(localDir, name), relPath, metaMap, tasks)
                    } else {
                        val safMod = if (modIdx >= 0) cursor.getLong(modIdx) else 0L
                        val safSize = if (sizeIdx >= 0) cursor.getLong(sizeIdx) else -1L
                        val target = File(localDir, name)
                        val tracked = metaMap[relPath]
                        // Skip SAF->local copy if SAF entry matches our last synced snapshot;
                        // prevents Android SAF's creation timestamp (=now) from clobbering PC mtime!
                        val matchesTrackedSaf = tracked != null &&
                            target.exists() &&
                            (safSize < 0 || tracked.safSize == safSize) &&
                            kotlin.math.abs(tracked.safMtimeMs - safMod) <= 2500L &&
                            (safSize < 0 || target.length() == safSize)
                        val needsCopy = if (matchesTrackedSaf) {
                            false
                        } else {
                            !target.exists() ||
                                (safMod > target.lastModified() + 1500L) ||
                                (safSize >= 0 && safSize != target.length() && safMod >= target.lastModified() - 1500L)
                        }
                        if (needsCopy) {
                            tasks.add(
                                SafCopyInTask(
                                    fileUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, docId),
                                    target = target,
                                    relPath = relPath,
                                    safSize = safSize,
                                    safMod = safMod
                                )
                            )
                        }
                    }
                }
            }
        }

        private data class SafChild(
            val docId: String,
            val uri: Uri,
            val isDir: Boolean,
            val lastModified: Long,
            val size: Long
        )

        private fun listSafChildren(
            context: Context,
            treeUri: Uri,
            parentDocId: String
        ): Map<String, SafChild> {
            val map = linkedMapOf<String, SafChild>()
            val childrenUri = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, parentDocId)
            val projection = arrayOf(
                DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                DocumentsContract.Document.COLUMN_MIME_TYPE,
                DocumentsContract.Document.COLUMN_LAST_MODIFIED,
                DocumentsContract.Document.COLUMN_SIZE
            )
            context.contentResolver.query(childrenUri, projection, null, null, null)?.use { cursor ->
                val idIdx = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_DOCUMENT_ID)
                val nameIdx = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_DISPLAY_NAME)
                val mimeIdx = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_MIME_TYPE)
                val modIdx = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_LAST_MODIFIED)
                val sizeIdx = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_SIZE)
                while (cursor.moveToNext()) {
                    val docId = if (idIdx >= 0) cursor.getString(idIdx) else continue
                    val name = if (nameIdx >= 0) cursor.getString(nameIdx) else continue
                    val mime = if (mimeIdx >= 0) cursor.getString(mimeIdx) else ""
                    val mod = if (modIdx >= 0) cursor.getLong(modIdx) else 0L
                    val size = if (sizeIdx >= 0) cursor.getLong(sizeIdx) else 0L
                    map[name] = SafChild(
                        docId = docId,
                        uri = DocumentsContract.buildDocumentUriUsingTree(treeUri, docId),
                        isDir = mime == DocumentsContract.Document.MIME_TYPE_DIR,
                        lastModified = mod,
                        size = size
                    )
                }
            }
            return map
        }

        fun mirrorLocalToSaf(context: Context, localRoot: File, treeUri: Uri) {
            runCatching {
                val rootDocId = DocumentsContract.getTreeDocumentId(treeUri)
                val metaMap = loadSafMeta(localRoot)
                val tasks = mutableListOf<SafWriteOutTask>()
                collectLocalDirToSaf(context, localRoot, treeUri, rootDocId, "", metaMap, tasks)
                if (tasks.isNotEmpty()) {
                    val resolver = context.contentResolver
                    runBlocking(safPool) {
                        tasks.map { task ->
                            async {
                                runCatching {
                                    resolver.openOutputStream(task.destUri, "wt")?.buffered(256 * 1024)?.use { out ->
                                        task.entry.inputStream().buffered(256 * 1024).use { input ->
                                            input.copyTo(out, 256 * 1024)
                                        }
                                    }
                                    val postMeta = querySafDocMeta(context, task.destUri)
                                    metaMap[task.relPath] = SafEntryMeta(
                                        safSize = postMeta?.first ?: task.entry.length(),
                                        safMtimeMs = postMeta?.second ?: System.currentTimeMillis(),
                                        localMtimeMs = task.entry.lastModified()
                                    )
                                }
                            }
                        }.awaitAll()
                    }
                    saveSafMeta(localRoot, metaMap)
                }
            }
        }

        private fun collectLocalDirToSaf(
            context: Context,
            localDir: File,
            treeUri: Uri,
            parentDocId: String,
            relPrefix: String,
            metaMap: Map<String, SafEntryMeta>,
            tasks: MutableList<SafWriteOutTask>
        ) {
            val files = localDir.listFiles() ?: return
            val existing = listSafChildren(context, treeUri, parentDocId)
            val parentUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, parentDocId)
            val resolver = context.contentResolver
            for (entry in files) {
                if (entry.name.startsWith(".liersync") || entry.name.contains(".liersync_part")) continue
                val child = existing[entry.name]
                val relPath = if (relPrefix.isEmpty()) entry.name else "$relPrefix/${entry.name}"
                if (entry.isDirectory) {
                    val subDocId = if (child != null && child.isDir) {
                        child.docId
                    } else {
                        val created = DocumentsContract.createDocument(
                            resolver,
                            parentUri,
                            DocumentsContract.Document.MIME_TYPE_DIR,
                            entry.name
                        ) ?: continue
                        DocumentsContract.getDocumentId(created)
                    }
                    collectLocalDirToSaf(context, entry, treeUri, subDocId, relPath, metaMap, tasks)
                } else if (entry.isFile) {
                    val tracked = metaMap[relPath]
                    val alreadySyncedFromLocal = child != null &&
                        !child.isDir &&
                        tracked != null &&
                        kotlin.math.abs(tracked.localMtimeMs - entry.lastModified()) <= 2000L &&
                        child.size == entry.length()
                    val needsWrite = if (alreadySyncedFromLocal) {
                        false
                    } else {
                        child == null ||
                            child.isDir ||
                            entry.lastModified() > child.lastModified + 1500L ||
                            (entry.length() != child.size && entry.lastModified() >= child.lastModified)
                    }
                    if (needsWrite) {
                        val destUri = if (child != null && !child.isDir) {
                            child.uri
                        } else {
                            val ext = entry.extension.lowercase(Locale.ROOT)
                            val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)
                                ?: "application/octet-stream"
                            DocumentsContract.createDocument(resolver, parentUri, mime, entry.name)
                                ?: continue
                        }
                        tasks.add(SafWriteOutTask(entry = entry, destUri = destUri, relPath = relPath))
                    }
                }
            }
        }

        fun pullClipboardAsync(context: Context) {
            val intent = Intent(context, LierSyncService::class.java).apply {
                action = ACTION_PULL_CLIPBOARD
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
        }

        fun checkClipboardIfAuto(context: Context) {
            if (!LierSyncState.autoClipboard.value) return
            val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
            readClipboardImagePngFromContext(context, cm)?.let { (w, h, png) ->
                pushImageToActivePeers(w, h, png)
                return
            }
            val text = cm?.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
                ?.coerceToText(context)?.toString()
            if (!text.isNullOrEmpty()) {
                pushTextToActivePeers(text)
            }
        }

        fun pushImageToActivePeers(width: Int, height: Int, pngBytes: ByteArray) {
            val targets = activeTargetAddrs()
            if (targets.isEmpty()) return
            CoroutineScope(Dispatchers.IO).launch {
                for (addr in targets) {
                    val res = LierSyncNative.pushClipboardImageBytes(addr, width, height, pngBytes, false)
                    val obj = runCatching { JSONObject(res) }.getOrNull()
                    if (obj?.optBoolean("ok") == true && obj.optString("skipped").isEmpty()) {
                        LierSyncState.addClipboardRecord("Отправлено", addr, "[Image ${width}x${height}]")
                    }
                }
            }
        }

        fun pushImageManual(
            context: Context,
            width: Int,
            height: Int,
            pngBytes: ByteArray,
            preferredAddr: String? = null
        ) {
            val l = LierSyncState.language.value
            val targets = buildList {
                addAll(activeTargetAddrs())
                val pref = preferredAddr?.trim().orEmpty()
                if (pref.isNotEmpty() && pref !in this) add(pref)
            }
            if (targets.isEmpty()) {
                val msg = tr(l, "Нет активного устройства для отправки картинки", "No active peer for clipboard image")
                LierSyncState.addLog(msg)
                showToastGlobal(context, msg)
                return
            }
            CoroutineScope(Dispatchers.IO).launch {
                var sentAny = false
                var lastErr = ""
                for (addr in targets) {
                    val res = LierSyncNative.pushClipboardImageBytes(addr, width, height, pngBytes, true)
                    val obj = runCatching { JSONObject(res) }.getOrNull()
                    if (obj?.optBoolean("ok") == true) {
                        LierSyncState.addClipboardRecord("Отправлено", addr, "[Image ${width}x${height}]")
                        LierSyncState.addLog("${tr(l, "Картинка буфера отправлена на", "Clipboard image sent to")} $addr (${width}x${height})")
                        sentAny = true
                    } else {
                        lastErr = obj?.optString("error") ?: res
                    }
                }
                if (sentAny) {
                    showToastGlobal(context, tr(l, "Картинка отправлена", "Image sent"))
                } else if (lastErr.isNotEmpty()) {
                    showToastGlobal(context, lastErr)
                }
            }
        }

        fun readClipboardImagePngFromContext(
            context: Context,
            cm: ClipboardManager?
        ): Triple<Int, Int, ByteArray>? = runCatching {
            val clip = cm?.primaryClip ?: return@runCatching null
            if (clip.itemCount == 0) return@runCatching null
            val uri = clip.getItemAt(0).uri ?: return@runCatching null
            val mime = context.contentResolver.getType(uri).orEmpty()
            if (!mime.startsWith("image/") && !clip.description.hasMimeType("image/*")) {
                return@runCatching null
            }
            val decoded = context.contentResolver.openInputStream(uri)?.use { input ->
                BitmapFactory.decodeStream(input)
            } ?: return@runCatching null
            val maxDim = 1920
            val bmp = if (decoded.width > maxDim || decoded.height > maxDim) {
                val ratio = minOf(maxDim.toFloat() / decoded.width, maxDim.toFloat() / decoded.height)
                Bitmap.createScaledBitmap(
                    decoded,
                    (decoded.width * ratio).toInt().coerceAtLeast(1),
                    (decoded.height * ratio).toInt().coerceAtLeast(1),
                    true
                )
            } else {
                decoded
            }
            val baos = ByteArrayOutputStream()
            bmp.compress(Bitmap.CompressFormat.PNG, 100, baos)
            Triple(bmp.width, bmp.height, baos.toByteArray())
        }.getOrNull()

        fun pushClipboardNow(context: Context, targetAddr: String) {
            val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
            readClipboardImagePngFromContext(context, cm)?.let { (w, h, png) ->
                pushImageManual(context, w, h, png, targetAddr)
                return
            }
            val text = cm?.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
                ?.coerceToText(context)?.toString()
            if (text.isNullOrEmpty()) {
                val msg = tr(LierSyncState.language.value, "Буфер обмена пуст", "Clipboard is empty")
                LierSyncState.addLog(msg)
                showToastGlobal(context, msg)
                return
            }
            pushTextManual(context, text, targetAddr)
        }

        fun sendClipboardViaBluetooth(context: Context, mac: String) {
            val l = LierSyncState.language.value
            if (mac.isBlank()) {
                showToastGlobal(context, tr(l, "Выберите Bluetooth-устройство", "Select a Bluetooth device"))
                return
            }
            val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
            val img = readClipboardImagePngFromContext(context, cm)
            val text = cm?.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
                ?.coerceToText(context)?.toString()
            CoroutineScope(Dispatchers.IO).launch {
                val res = if (img != null) {
                    BluetoothSyncManager.sendClipboardImage(context, mac, img.first, img.second, img.third)
                } else if (!text.isNullOrEmpty()) {
                    BluetoothSyncManager.sendClipboardText(context, mac, text)
                } else {
                    Result.failure(IllegalStateException(tr(l, "Буфер пуст", "Clipboard is empty")))
                }
                res.onSuccess {
                    LierSyncState.addLog("${tr(l, "Отправлено по Bluetooth", "Sent via Bluetooth")} -> $mac")
                    showToastGlobal(context, tr(l, "Отправлено по Bluetooth", "Sent via Bluetooth"))
                }.onFailure { err ->
                    LierSyncState.addLog("BT: ${err.message}")
                    showToastGlobal(context, err.message ?: "Bluetooth error")
                }
            }
        }

        fun sendFilesViaBluetooth(context: Context, mac: String, paths: List<String>) {
            val l = LierSyncState.language.value
            if (mac.isBlank() || paths.isEmpty()) {
                showToastGlobal(context, tr(l, "Выберите устройство Bluetooth и файлы", "Pick Bluetooth device & files"))
                return
            }
            CoroutineScope(Dispatchers.IO).launch {
                BluetoothSyncManager.sendFiles(context, mac, paths)
                    .onSuccess { count ->
                        LierSyncState.addLog("${tr(l, "Файлов по Bluetooth", "Bluetooth files sent")}: $count -> $mac")
                        showToastGlobal(context, "${tr(l, "Отправлено", "Sent")}: $count")
                    }
                    .onFailure { err ->
                        LierSyncState.addLog("BT: ${err.message}")
                        showToastGlobal(context, err.message ?: "Bluetooth error")
                    }
            }
        }
    }
}
