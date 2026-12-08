// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only
package org.larevole.liersync.nativebridge

import androidx.compose.runtime.Immutable
import org.json.JSONArray
import org.json.JSONObject

@Immutable
data class NodeInfo(
    val deviceId: String,
    val deviceName: String,
    val fingerprint: String,
    val os: String,
    val p2pPort: Int,
    val receiveDir: String,
    val localIps: List<String> = emptyList()
)

@Immutable
data class PeerItem(
    val deviceId: String,
    val deviceName: String,
    val os: String,
    val addr: String
)

@Immutable
data class ChannelItem(
    val medium: String,
    val available: Boolean,
    val endpointHint: String,
    val bandwidthNote: String
)

@Immutable
data class TrustedPeerItem(
    val deviceId: String,
    val deviceName: String,
    val fingerprint: String,
    val addedAt: String
)

@Immutable
data class SyncPreviewDto(
    val toDownload: Int,
    val toUpload: Int,
    val conflicts: Int,
    val legacyCount: Int = 0,
    val error: String? = null
)

@Immutable
data class FtpServerStatusDto(
    val running: Boolean,
    val port: Int = 2121,
    val rootDir: String = "",
    val urls: List<String> = emptyList(),
    val error: String? = null
)

@Immutable
data class FolderSyncSideDto(
    val size: Long,
    val mtime: Long
)

@Immutable
data class ComparisonItemDto(
    val relPath: String,
    val status: String,
    val action: String,
    val left: FolderSyncSideDto?,
    val right: FolderSyncSideDto?,
    val legacyRightPath: String? = null,
    val rawJson: String
)

@Immutable
data class FolderCompareResultDto(
    val ok: Boolean,
    val leftRoot: String = "",
    val rightRoot: String = "",
    val items: List<ComparisonItemDto> = emptyList(),
    val identicalCount: Int = 0,
    val onlyLeftCount: Int = 0,
    val onlyRightCount: Int = 0,
    val differentCount: Int = 0,
    val conflictCount: Int = 0,
    val movedCount: Int = 0,
    val error: String? = null
)

sealed interface MobileEvent {
    data class IncomingTransferRequest(
        val transferId: String,
        val fromPeer: String,
        val peerTrusted: Boolean,
        val medium: String,
        val fileName: String,
        val relPath: String?,
        val fileSize: Long
    ) : MobileEvent

    data class IncomingFile(
        val fromPeer: String,
        val fileName: String,
        val relPath: String?,
        val savedPath: String,
        val bytes: Long
    ) : MobileEvent

    data class ClipboardReceived(
        val fromPeer: String,
        val preview: String,
        val fullText: String
    ) : MobileEvent

    data class ClipboardImageReceived(
        val fromPeer: String,
        val width: Int,
        val height: Int,
        val pngPath: String
    ) : MobileEvent

    data class SyncActivity(val folderId: String, val message: String) : MobileEvent
    data class TransferActivity(
        val peer: String,
        val direction: String,
        val relPath: String,
        val bytes: Long,
        val totalBytes: Long,
        val completed: Boolean
    ) : MobileEvent
    data class PeerPaired(val peer: TrustedPeerItem) : MobileEvent
    data class Error(val message: String) : MobileEvent
}

@Immutable
data class FolderSyncProgressDto(
    val running: Boolean = false,
    val paused: Boolean = false,
    val waitingNetwork: Boolean = false,
    val doneItems: Int = 0,
    val totalItems: Int = 0,
    val bytesDone: Long = 0L,
    val totalBytes: Long = 0L,
    val speedBps: Long = 0L,
    val currentPath: String = ""
)

@Immutable
data class SavedSyncCheckpointDto(
    val hasSaved: Boolean = false,
    val remaining: Int = 0,
    val mode: String = "",
    val leftDir: String = ""
)

object LierSyncNative {
    @Volatile
    var nativeLoaded: Boolean = false
        private set

    init {
        val runtime = System.getProperty("java.runtime.name").orEmpty()
        if (runtime.contains("Android", ignoreCase = true)) {
            System.loadLibrary("liersync_android")
            nativeLoaded = true
        }
    }

    external fun initNode(appFilesDir: String, receiveDir: String, deviceName: String): String
    external fun setExtraLanIpsJson(ipsJson: String)
    external fun getPeersJson(): String
    external fun pollEventsJson(): String
    external fun sendBatchJson(targetAddr: String, pathsJson: String): String
    external fun registerSharedFolder(folderId: String, dirPath: String)
    external fun compareFolderJson(targetAddr: String, folderId: String, dirPath: String): String
    external fun syncFolderJson(targetAddr: String, folderId: String, dirPath: String, directionCode: String): String
    external fun pushClipboardJson(targetAddr: String, text: String, force: Boolean): String
    external fun pushClipboardImageBytes(targetAddr: String, width: Int, height: Int, pngBytes: ByteArray, force: Boolean): String
    external fun pullClipboardJson(targetAddr: String): String
    external fun pingPeerJson(targetAddr: String): String
    external fun getChannelsJson(relayEndpoint: String, lang: String): String
    external fun setSecurityConfigJson(configJson: String): String
    external fun pairWithPeerJson(targetAddr: String, pin: String): String
    external fun generatePairingQrPng(addrStr: String, pinStr: String, sizePx: Int): ByteArray
    external fun parsePairingUriJson(rawUri: String): String
    external fun setPowerSaveMode(enabled: Boolean)
    external fun isPathSuppressed(path: String): Boolean
    external fun triggerDiscovery()
    external fun startFtpServerJson(rootDir: String, port: Int, username: String, password: String, readOnly: Boolean): String
    external fun stopFtpServer()
    external fun getFtpServerStatusJson(): String
    external fun compareFoldersOnceJson(
        mode: String,
        leftDir: String,
        rightTarget: String,
        ftpConfigJson: String,
        computeHash: Boolean,
        preset: String
    ): String
    external fun executeFolderSyncOnceJson(
        mode: String,
        leftDir: String,
        rightTarget: String,
        ftpConfigJson: String,
        itemsJson: String
    ): String
    external fun getFolderSyncProgressJson(): String
    external fun pauseFolderSync()
    external fun resumeFolderSync()
    external fun cancelFolderSync()
    external fun getSavedSyncCheckpointJson(): String
    external fun resumeSavedFolderSyncJson(): String
    external fun discardSavedSyncCheckpoint()
    external fun respondIncomingTransfer(transferId: String, accepted: Boolean)
    external fun sendQuickModeJson(
        mode: String,
        target: String,
        ftpConfigJson: String,
        pathsJson: String
    ): String
    external fun pullQuickModeJson(
        mode: String,
        target: String,
        ftpConfigJson: String,
        receiveDir: String
    ): String
    external fun compareSharedFolderEndpointJson(
        mode: String,
        folderId: String,
        dirPath: String,
        target: String,
        ftpConfigJson: String,
        directionCode: String,
        conflictPolicy: String,
        legacyPolicy: String
    ): String
    external fun syncSharedFolderEndpointJson(
        mode: String,
        folderId: String,
        dirPath: String,
        target: String,
        ftpConfigJson: String,
        directionCode: String,
        conflictPolicy: String,
        legacyPolicy: String
    ): String

    fun parseNodeInfo(raw: String): NodeInfo? = runCatching {
        val obj = JSONObject(raw)
        if (obj.has("error")) return null
        val ipsArr = obj.optJSONArray("local_ips")
        val ips = if (ipsArr != null) {
            List(ipsArr.length()) { ipsArr.optString(it) }.filter { it.isNotBlank() }
        } else {
            emptyList()
        }
        NodeInfo(
            deviceId = obj.optString("device_id"),
            deviceName = obj.optString("device_name"),
            fingerprint = obj.optString("fingerprint"),
            os = obj.optString("os"),
            p2pPort = obj.optInt("p2p_port", 47789),
            receiveDir = obj.optString("receive_dir"),
            localIps = ips
        )
    }.getOrNull()

    fun parsePeers(raw: String): List<PeerItem> = runCatching {
        val arr = JSONArray(raw)
        List(arr.length()) { idx ->
            val o = arr.getJSONObject(idx)
            PeerItem(
                deviceId = o.optString("device_id"),
                deviceName = o.optString("device_name"),
                os = o.optString("os"),
                addr = o.optString("addr")
            )
        }
    }.getOrDefault(emptyList())

    fun parseChannels(raw: String): List<ChannelItem> = runCatching {
        val arr = JSONArray(raw)
        List(arr.length()) { idx ->
            val o = arr.getJSONObject(idx)
            ChannelItem(
                medium = o.optString("medium"),
                available = o.optBoolean("available"),
                endpointHint = o.optString("endpoint_hint"),
                bandwidthNote = o.optString("bandwidth_note")
            )
        }
    }.getOrDefault(emptyList())

    fun parseEvents(raw: String): List<MobileEvent> = runCatching {
        val arr = JSONArray(raw)
        buildList {
            for (i in 0 until arr.length()) {
                val o = arr.getJSONObject(i)
                when (o.optString("kind")) {
                    "IncomingTransferRequest" -> add(
                        MobileEvent.IncomingTransferRequest(
                            transferId = o.optString("transfer_id"),
                            fromPeer = o.optString("from_peer"),
                            peerTrusted = o.optBoolean("peer_trusted", false),
                            medium = o.optString("medium", "P2P"),
                            fileName = o.optString("file_name"),
                            relPath = o.optString("rel_path").takeIf { it.isNotBlank() && it != "null" },
                            fileSize = o.optLong("file_size")
                        )
                    )
                    "IncomingFile" -> add(
                        MobileEvent.IncomingFile(
                            fromPeer = o.optString("from_peer"),
                            fileName = o.optString("file_name"),
                            relPath = o.optString("rel_path").takeIf { it.isNotBlank() && it != "null" },
                            savedPath = o.optString("saved_path"),
                            bytes = o.optLong("bytes")
                        )
                    )
                    "ClipboardReceived" -> add(
                        MobileEvent.ClipboardReceived(
                            fromPeer = o.optString("from_peer"),
                            preview = o.optString("text_preview"),
                            fullText = o.optString("full_text")
                        )
                    )
                    "ClipboardImageReceived" -> add(
                        MobileEvent.ClipboardImageReceived(
                            fromPeer = o.optString("from_peer"),
                            width = o.optInt("width"),
                            height = o.optInt("height"),
                            pngPath = o.optString("png_path")
                        )
                    )
                    "SyncActivity" -> add(
                        MobileEvent.SyncActivity(
                            folderId = o.optString("folder_id"),
                            message = o.optString("message")
                        )
                    )
                    "TransferActivity" -> add(
                        MobileEvent.TransferActivity(
                            peer = o.optString("peer"),
                            direction = o.optString("direction"),
                            relPath = o.optString("rel_path"),
                            bytes = o.optLong("bytes"),
                            totalBytes = o.optLong("total_bytes"),
                            completed = o.optBoolean("completed")
                        )
                    )
                    "PeerPaired" -> add(
                        MobileEvent.PeerPaired(
                            TrustedPeerItem(
                                deviceId = o.optString("device_id"),
                                deviceName = o.optString("device_name"),
                                fingerprint = o.optString("fingerprint"),
                                addedAt = o.optString("added_at")
                            )
                        )
                    )
                    "Error" -> add(MobileEvent.Error(o.optString("message")))
                }
            }
        }
    }.getOrDefault(emptyList())

    fun parsePreview(raw: String): SyncPreviewDto = runCatching {
        val o = JSONObject(raw)
        if (o.has("error")) {
            SyncPreviewDto(0, 0, 0, 0, o.optString("error"))
        } else {
            SyncPreviewDto(
                toDownload = o.optJSONArray("to_download")?.length() ?: 0,
                toUpload = o.optJSONArray("to_upload")?.length() ?: 0,
                conflicts = o.optJSONArray("conflicts")?.length() ?: 0,
                legacyCount = o.optInt("legacy_count", 0)
            )
        }
    }.getOrElse { SyncPreviewDto(0, 0, 0, 0, it.message) }

    fun parseFtpStatus(raw: String): FtpServerStatusDto = runCatching {
        val o = JSONObject(raw)
        if (o.has("ok") && !o.optBoolean("ok")) {
            return@runCatching FtpServerStatusDto(running = false, error = o.optString("error"))
        }
        val running = o.optBoolean("running", o.optBoolean("ok", false))
        val urlsArr = o.optJSONArray("urls")
        val urls = if (urlsArr != null) {
            List(urlsArr.length()) { urlsArr.optString(it) }.filter { it.isNotBlank() }
        } else {
            emptyList()
        }
        FtpServerStatusDto(
            running = running,
            port = o.optInt("port", 2121),
            rootDir = o.optString("root_dir"),
            urls = urls
        )
    }.getOrElse { FtpServerStatusDto(running = false, error = it.message) }

    fun parseFolderCompareResult(raw: String): FolderCompareResultDto = runCatching {
        val o = JSONObject(raw)
        if (!o.optBoolean("ok", false)) {
            return@runCatching FolderCompareResultDto(ok = false, error = o.optString("error"))
        }
        val arr = o.optJSONArray("items") ?: JSONArray()
        val items = buildList {
            for (i in 0 until arr.length()) {
                val itObj = arr.optJSONObject(i) ?: continue
                val lObj = itObj.optJSONObject("left")
                val rObj = itObj.optJSONObject("right")
                add(
                    ComparisonItemDto(
                        relPath = itObj.optString("rel_path"),
                        status = itObj.optString("status"),
                        action = itObj.optString("action"),
                        left = lObj?.let { FolderSyncSideDto(it.optLong("size"), it.optLong("mtime")) },
                        right = rObj?.let { FolderSyncSideDto(it.optLong("size"), it.optLong("mtime")) },
                        legacyRightPath = itObj.optString("legacy_right_path").takeIf { it.isNotBlank() },
                        rawJson = itObj.toString()
                    )
                )
            }
        }
        val counts = o.optJSONObject("counts")
        FolderCompareResultDto(
            ok = true,
            leftRoot = o.optString("left_root"),
            rightRoot = o.optString("right_root"),
            items = items,
            identicalCount = counts?.optInt("identical") ?: 0,
            onlyLeftCount = counts?.optInt("only_left") ?: 0,
            onlyRightCount = counts?.optInt("only_right") ?: 0,
            differentCount = counts?.optInt("different") ?: 0,
            conflictCount = counts?.optInt("conflicts") ?: 0,
            movedCount = counts?.optInt("moved") ?: 0
        )
    }.getOrElse { FolderCompareResultDto(ok = false, error = it.message) }

    fun parseFolderSyncProgress(raw: String): FolderSyncProgressDto = runCatching {
        val o = JSONObject(raw)
        FolderSyncProgressDto(
            running = o.optBoolean("running", false),
            paused = o.optBoolean("paused", false),
            waitingNetwork = o.optBoolean("waiting_network", false),
            doneItems = o.optInt("done_items", 0),
            totalItems = o.optInt("total_items", 0),
            bytesDone = o.optLong("bytes_done", 0L),
            totalBytes = o.optLong("total_bytes", 0L),
            speedBps = o.optLong("speed_bps", 0L),
            currentPath = o.optString("current_path")
        )
    }.getOrDefault(FolderSyncProgressDto())

    fun parseSavedCheckpoint(raw: String): SavedSyncCheckpointDto = runCatching {
        val o = JSONObject(raw)
        SavedSyncCheckpointDto(
            hasSaved = o.optBoolean("has_saved", false),
            remaining = o.optInt("remaining", 0),
            mode = o.optString("mode"),
            leftDir = o.optString("left_dir")
        )
    }.getOrDefault(SavedSyncCheckpointDto())
}
