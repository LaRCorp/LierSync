// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::error::{LierError, Result};
use crate::folder_sync::FolderFileInfo;
use crate::merkle::MerkleTree;
use crate::security::SessionCipher;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Frame {
    KeyExchange {
        public_key: [u8; 32],
    },
    Hello {
        device_id: String,
        device_name: String,
        os: String,
        #[serde(default)]
        fingerprint: String,
        #[serde(default)]
        p2p_port: Option<u16>,
    },
    PairRequest {
        device_id: String,
        device_name: String,
        fingerprint: String,
        pin: String,
    },
    PairResponse {
        accepted: bool,
        device_id: String,
        device_name: String,
        fingerprint: String,
        reason: String,
    },
    QuickSendOffer {
        transfer_id: String,
        file_name: String,
        #[serde(default)]
        rel_path: Option<String>,
        file_size: u64,
        sha256: String,
        #[serde(default)]
        file_mtime: i64,
    },
    QuickSendAccept {
        transfer_id: String,
        accepted: bool,
        #[serde(default)]
        resume_offset: u64,
    },
    FileChunk {
        transfer_id: String,
        offset: u64,
        data: Vec<u8>,
    },
    QuickSendDone {
        transfer_id: String,
    },
    SyncTreeRequest {
        folder_id: String,
    },
    SyncTreeResponse {
        folder_id: String,
        tree: MerkleTree,
    },
    SyncChunkRequest {
        folder_id: String,
        rel_path: String,
        chunk_index: usize,
    },
    SyncChunkData {
        folder_id: String,
        rel_path: String,
        chunk_index: usize,
        total_chunks: usize,
        file_mtime: i64,
        data: Vec<u8>,
    },
    ClipboardPush {
        sender_id: String,
        sender_name: String,
        sha256: String,
        text: String,
    },
    ClipboardImagePush {
        sender_id: String,
        sender_name: String,
        sha256: String,
        width: u32,
        height: u32,
        png_bytes: Vec<u8>,
    },
    ClipboardPullRequest,
    ClipboardPullResponse {
        sender_name: String,
        sha256: String,
        text: String,
    },
    ClipboardImageResponse {
        sender_name: String,
        sha256: String,
        width: u32,
        height: u32,
        png_bytes: Vec<u8>,
    },
    FolderSyncRequest {
        folder_path: String,
        compute_hash: bool,
    },
    FolderSyncResult {
        root_hash: String,
        files: Vec<FolderFileInfo>,
    },
    FolderSyncPullFile {
        folder_path: String,
        rel_path: String,
        #[serde(default)]
        resume_offset: u64,
    },
    FolderSyncPushFile {
        folder_path: String,
        rel_path: String,
        file_size: u64,
        sha256: String,
        #[serde(default)]
        file_mtime: i64,
        #[serde(default)]
        resume_offset: u64,
    },
    FolderSyncDeleteFile {
        folder_path: String,
        rel_path: String,
    },
    FolderSyncMoveFile {
        folder_path: String,
        from_rel: String,
        to_rel: String,
    },
    Ack {
        message: String,
    },
    Error {
        message: String,
    },
}

const MAX_FRAME_LEN: usize = 16 * 1024 * 1024; // 16 MiB safety cap

pub async fn write_frame<W: AsyncWriteExt + Unpin>(writer: &mut W, frame: &Frame) -> Result<()> {
    let mut plain = SessionCipher::Plain;
    write_frame_with(writer, frame, &mut plain).await
}

pub async fn write_frame_with<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    frame: &Frame,
    cipher: &mut SessionCipher,
) -> Result<()> {
    let raw = serde_json::to_vec(frame)?;
    let payload = cipher.seal(&raw)?;
    let len =
        u32::try_from(payload.len()).map_err(|_| LierError::Protocol("Frame too large".into()))?;
    let mut packet = Vec::with_capacity(4 + payload.len());
    packet.extend_from_slice(&len.to_be_bytes());
    packet.extend_from_slice(&payload);
    writer.write_all(&packet).await?;
    writer.flush().await?;
    Ok(())
}

pub async fn read_frame<R: AsyncReadExt + Unpin>(reader: &mut R) -> Result<Option<Frame>> {
    let mut plain = SessionCipher::Plain;
    read_frame_with(reader, &mut plain).await
}

pub async fn read_frame_with<R: AsyncReadExt + Unpin>(
    reader: &mut R,
    cipher: &mut SessionCipher,
) -> Result<Option<Frame>> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_FRAME_LEN {
        return Err(LierError::Protocol(format!(
            "Incoming frame exceeds max size ({len} bytes)"
        )));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    let raw = cipher.open(&payload)?;
    let frame = serde_json::from_slice(&raw)?;
    Ok(Some(frame))
}
