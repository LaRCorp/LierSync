// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only
package org.larevole.liersync

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.larevole.liersync.nativebridge.LierSyncNative
import org.larevole.liersync.nativebridge.MobileEvent
import org.larevole.liersync.service.LierSyncState
import org.larevole.liersync.service.MobileSharedFolder
import org.larevole.liersync.service.PendingIncomingOffer

class LierSyncV15UnitTest {
    @Test
    fun parsePreview_parsesLegacyCountAndErrors() {
        val raw = """{"to_download":["a.txt"],"to_upload":["b.txt","c.txt"],"conflicts":[],"legacy_count":3}"""
        val preview = LierSyncNative.parsePreview(raw)
        assertNull(preview.error)
        assertEquals(1, preview.toDownload)
        assertEquals(2, preview.toUpload)
        assertEquals(0, preview.conflicts)
        assertEquals(3, preview.legacyCount)

        val errPreview = LierSyncNative.parsePreview("""{"error":"FTP timeout"}""")
        assertEquals("FTP timeout", errPreview.error)
    }

    @Test
    fun parseEvents_parsesIncomingTransferRequestWithTrustAndMedium() {
        val raw = """[
            {
                "kind":"IncomingTransferRequest",
                "transfer_id":"tx-42",
                "from_peer":"Laptop-PC",
                "peer_trusted":true,
                "medium":"P2P",
                "file_name":"photo.jpg",
                "rel_path":"DCIM/photo.jpg",
                "file_size":2048
            }
        ]"""
        val events = LierSyncNative.parseEvents(raw)
        assertEquals(1, events.size)
        val req = events[0] as MobileEvent.IncomingTransferRequest
        assertEquals("tx-42", req.transferId)
        assertEquals("Laptop-PC", req.fromPeer)
        assertTrue(req.peerTrusted)
        assertEquals("P2P", req.medium)
        assertEquals("photo.jpg", req.fileName)
        assertEquals("DCIM/photo.jpg", req.relPath)
        assertEquals(2048L, req.fileSize)
    }

    @Test
    fun mobileSharedFolder_formatsTargetModesAndLegacyPolicies() {
        val localFolder = MobileSharedFolder(
            id = "music",
            dirPath = "/storage/emulated/0/Music",
            remoteAddr = "",
            autoSync = true,
            directionCode = "send_only",
            status = "Auto",
            targetMode = "local",
            localTargetPath = "/storage/sdcard1/Music",
            legacyPolicy = "archive"
        )
        assertEquals("Local", localFolder.targetModeLabel("en"))
        assertEquals("/storage/sdcard1/Music", localFolder.targetSummary())
        assertEquals("В архив", localFolder.legacyPolicyLabel("ru"))
        assertTrue(localFolder.legacyPolicyDescription("en").contains(".liersync-archive"))

        val ftpFolder = MobileSharedFolder(
            id = "docs",
            dirPath = "/tmp/docs",
            remoteAddr = "",
            autoSync = true,
            directionCode = "bidirectional",
            status = "Auto",
            targetMode = "ftp",
            ftpHost = "192.168.43.1",
            ftpPort = 2121,
            ftpUser = "user",
            ftpPass = "pass",
            ftpPath = "/Docs"
        )
        assertEquals("ftp://192.168.43.1:2121/Docs", ftpFolder.targetSummary())
        val ftpJson = JSONObject(ftpFolder.toFtpConfigJson())
        assertEquals("192.168.43.1", ftpJson.getString("host"))
        assertEquals(2121, ftpJson.getInt("port"))
        assertEquals("/Docs", ftpJson.getString("remote_dir"))
    }

    @Test
    fun incomingApprovalQueue_supportsSingleAndBatchDecisions() {
        LierSyncState.setIncomingPolicy("ask_always")
        assertEquals("ask_always", LierSyncState.incomingPolicy.value)

        var decision1: Boolean? = null
        var decision2: Boolean? = null
        var decision3: Boolean? = null

        LierSyncState.enqueueIncomingOffer(
            PendingIncomingOffer("id-1", "PeerA", false, "Bluetooth", "a.txt", null, 100L)
        ) { decision1 = it }
        LierSyncState.enqueueIncomingOffer(
            PendingIncomingOffer("id-2", "PeerA", false, "Bluetooth", "b.txt", null, 200L)
        ) { decision2 = it }
        LierSyncState.enqueueIncomingOffer(
            PendingIncomingOffer("id-3", "PeerB", true, "Bluetooth", "c.txt", null, 300L)
        ) { decision3 = it }

        assertEquals(3, LierSyncState.pendingIncoming.value.size)

        LierSyncState.respondIncomingOffer("id-3", false)
        assertEquals(false, decision3)
        assertEquals(2, LierSyncState.pendingIncoming.value.size)

        LierSyncState.respondIncomingOfferAll("PeerA", true)
        assertEquals(true, decision1)
        assertEquals(true, decision2)
        assertTrue(LierSyncState.pendingIncoming.value.isEmpty())

        LierSyncState.setConfirmOutgoingSend(false)
        assertFalse(LierSyncState.confirmOutgoingSend.value)
        LierSyncState.setConfirmOutgoingSend(true)
        assertTrue(LierSyncState.confirmOutgoingSend.value)
    }
}
