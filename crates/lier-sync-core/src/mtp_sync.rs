// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use crate::error::{LierError, Result};
use crate::folder_sync::{
    ComparisonItem, ComparisonResult, FolderSyncProgress, FolderSyncReport, SyncPreset,
};
#[cfg(windows)]
use crate::fs_guard::is_internal_sync_artifact;
#[cfg(windows)]
use crate::transport::expand_paths_for_send;
use crate::transport::{TransferControl, TransferProgress};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MtpDeviceInfo {
    pub device_id: String,
    pub friendly_name: String,
    pub manufacturer: String,
    pub description: String,
}

impl MtpDeviceInfo {
    pub fn display_label(&self) -> String {
        if !self.friendly_name.trim().is_empty() {
            if self.manufacturer.trim().is_empty()
                || self
                    .friendly_name
                    .to_lowercase()
                    .contains(&self.manufacturer.to_lowercase())
            {
                self.friendly_name.clone()
            } else {
                format!("{} — {}", self.manufacturer, self.friendly_name)
            }
        } else if !self.description.trim().is_empty() {
            self.description.clone()
        } else {
            self.device_id.clone()
        }
    }
}

/// Normalize an MTP device subpath such as `"Internal shared storage/Download/LierSync"`
/// into clean forward-slash segments.
pub fn normalize_mtp_segments(subpath: &str) -> Vec<String> {
    subpath
        .replace('\\', "/")
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != ".")
        .map(str::to_string)
        .collect()
}

#[cfg(windows)]
mod win_wpd {
    use super::*;
    use crate::folder_sync::{
        FolderFileInfo, SyncAction, compare_folders as compare_folder_maps,
        find_size_matched_candidate_paths, resolve_effective_action, safe_join_rel, scan_folder,
    };
    use crate::merkle::{create_conflict_copy, hash_bytes, hash_file};
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;
    use std::ffi::c_void;
    use std::fs::{self, File};
    use std::io::{Read, Write};

    fn hex_encode(bytes: &[u8]) -> String {
        use std::fmt::Write as _;
        let mut out = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            let _ = write!(&mut out, "{b:02x}");
        }
        out
    }
    use windows::Win32::Devices::PortableDevices::{
        IPortableDevice, IPortableDeviceContent, IPortableDeviceKeyCollection,
        IPortableDeviceManager, IPortableDevicePropVariantCollection, IPortableDeviceProperties,
        IPortableDeviceResources, IPortableDeviceValues, PORTABLE_DEVICE_DELETE_NO_RECURSION,
        PortableDevice, PortableDeviceKeyCollection, PortableDeviceManager,
        PortableDevicePropVariantCollection, PortableDeviceValues, WPD_CLIENT_MAJOR_VERSION,
        WPD_CLIENT_NAME, WPD_CONTENT_TYPE_FOLDER, WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT,
        WPD_DEVICE_OBJECT_ID, WPD_OBJECT_CONTENT_TYPE, WPD_OBJECT_DATE_MODIFIED, WPD_OBJECT_ID,
        WPD_OBJECT_NAME, WPD_OBJECT_ORIGINAL_FILE_NAME, WPD_OBJECT_PARENT_ID, WPD_OBJECT_SIZE,
        WPD_RESOURCE_DEFAULT,
    };
    use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
    use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize, IStream, STGC_DEFAULT, STGM_READ,
    };
    use windows::Win32::System::Variant::VT_DATE;
    use windows::core::{GUID, HSTRING, PWSTR, Result as WinResult};

    const MTP_CHUNK_BYTES: usize = 64 * 1024;

    struct ComScope {
        should_uninit: bool,
    }

    impl ComScope {
        fn enter() -> Result<Self> {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr == S_OK || hr == S_FALSE {
                Ok(Self {
                    should_uninit: true,
                })
            } else if hr == RPC_E_CHANGED_MODE {
                Ok(Self {
                    should_uninit: false,
                })
            } else {
                Err(LierError::Protocol(format!(
                    "COM CoInitializeEx failed: 0x{:08X}",
                    hr.0 as u32
                )))
            }
        }
    }

    impl Drop for ComScope {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    struct CoMemPwstr(PWSTR);

    impl Drop for CoMemPwstr {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CoTaskMemFree(Some(self.0.as_ptr() as *const c_void)) };
            }
        }
    }

    fn pwstr_to_string(ptr: PWSTR) -> String {
        if ptr.is_null() {
            return String::new();
        }
        unsafe { ptr.to_string().unwrap_or_default() }
    }

    fn read_manager_string<F>(mut fetch: F) -> String
    where
        F: FnMut(PWSTR, *mut u32) -> WinResult<()>,
    {
        let mut len = 0u32;
        if fetch(PWSTR::null(), &mut len).is_err() || len == 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize];
        if fetch(PWSTR(buf.as_mut_ptr()), &mut len).is_err() {
            return String::new();
        }
        let nul_pos = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..nul_pos])
    }

    pub fn list_devices() -> Result<Vec<MtpDeviceInfo>> {
        let _com = ComScope::enter()?;
        let mgr: IPortableDeviceManager =
            unsafe { CoCreateInstance(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| LierError::Protocol(format!("Create PortableDeviceManager: {e}")))?;

        unsafe { mgr.RefreshDeviceList() }
            .map_err(|e| LierError::Protocol(format!("WPD RefreshDeviceList: {e}")))?;

        let mut count = 0u32;
        unsafe { mgr.GetDevices(std::ptr::null_mut(), &mut count) }
            .map_err(|e| LierError::Protocol(format!("WPD GetDevices count: {e}")))?;

        if count == 0 {
            return Ok(Vec::new());
        }

        let mut raw_ids = vec![PWSTR::null(); count as usize];
        unsafe { mgr.GetDevices(raw_ids.as_mut_ptr(), &mut count) }
            .map_err(|e| LierError::Protocol(format!("WPD GetDevices list: {e}")))?;

        let mut devices = Vec::with_capacity(count as usize);
        for raw_id in raw_ids.into_iter().take(count as usize) {
            let _guard = CoMemPwstr(raw_id);
            let device_id = pwstr_to_string(raw_id);
            if device_id.is_empty() {
                continue;
            }
            let h_id = HSTRING::from(&device_id);
            let friendly_name = read_manager_string(|buf, len| unsafe {
                mgr.GetDeviceFriendlyName(&h_id, buf, len)
            });
            let manufacturer = read_manager_string(|buf, len| unsafe {
                mgr.GetDeviceManufacturer(&h_id, buf, len)
            });
            let description = read_manager_string(|buf, len| unsafe {
                mgr.GetDeviceDescription(&h_id, buf, len)
            });

            devices.push(MtpDeviceInfo {
                device_id,
                friendly_name,
                manufacturer,
                description,
            });
        }
        Ok(devices)
    }

    struct WpdHandle {
        _com: ComScope,
        _device: IPortableDevice,
        content: IPortableDeviceContent,
        properties: IPortableDeviceProperties,
        resources: IPortableDeviceResources,
        meta_keys: IPortableDeviceKeyCollection,
    }

    impl WpdHandle {
        fn open(device_id: &str) -> Result<Self> {
            let com = ComScope::enter()?;
            let client_info: IPortableDeviceValues =
                unsafe { CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER) }
                    .map_err(|e| LierError::Protocol(format!("Create WPD client values: {e}")))?;
            unsafe {
                let _ = client_info.SetStringValue(&WPD_CLIENT_NAME, &HSTRING::from("LierSync"));
                let _ = client_info.SetUnsignedIntegerValue(&WPD_CLIENT_MAJOR_VERSION, 1);
            }

            let device: IPortableDevice =
                unsafe { CoCreateInstance(&PortableDevice, None, CLSCTX_INPROC_SERVER) }
                    .map_err(|e| LierError::Protocol(format!("Create PortableDevice: {e}")))?;

            let h_dev = HSTRING::from(device_id);
            unsafe { device.Open(&h_dev, &client_info) }
                .map_err(|e| LierError::Protocol(format!("Open MTP device '{device_id}': {e}")))?;

            let content = unsafe { device.Content() }
                .map_err(|e| LierError::Protocol(format!("WPD Content: {e}")))?;
            let properties = unsafe { content.Properties() }
                .map_err(|e| LierError::Protocol(format!("WPD Properties: {e}")))?;
            let resources = unsafe { content.Transfer() }
                .map_err(|e| LierError::Protocol(format!("WPD Transfer resources: {e}")))?;

            let meta_keys: IPortableDeviceKeyCollection = unsafe {
                CoCreateInstance(&PortableDeviceKeyCollection, None, CLSCTX_INPROC_SERVER)
            }
            .map_err(|e| LierError::Protocol(format!("WPD KeyCollection: {e}")))?;
            unsafe {
                meta_keys.Add(&WPD_OBJECT_NAME).ok();
                meta_keys.Add(&WPD_OBJECT_ORIGINAL_FILE_NAME).ok();
                meta_keys.Add(&WPD_OBJECT_CONTENT_TYPE).ok();
                meta_keys.Add(&WPD_OBJECT_SIZE).ok();
                meta_keys.Add(&WPD_OBJECT_DATE_MODIFIED).ok();
            }

            Ok(Self {
                _com: com,
                _device: device,
                content,
                properties,
                resources,
                meta_keys,
            })
        }

        fn list_children(&self, parent_id: &str) -> Result<Vec<WpdChild>> {
            let h_parent = HSTRING::from(parent_id);
            let enum_ids =
                unsafe { self.content.EnumObjects(0, &h_parent, None) }.map_err(|e| {
                    LierError::Protocol(format!("WPD EnumObjects on '{parent_id}': {e}"))
                })?;

            let mut children = Vec::new();
            let mut batch = [PWSTR::null(); 32];
            loop {
                let mut fetched = 0u32;
                let hr = unsafe { enum_ids.Next(&mut batch, &mut fetched) };
                if hr.is_err() || fetched == 0 {
                    break;
                }
                for raw in batch.iter_mut().take(fetched as usize) {
                    let guard = CoMemPwstr(*raw);
                    *raw = PWSTR::null();
                    let obj_id = pwstr_to_string(guard.0);
                    if obj_id.is_empty() {
                        continue;
                    }
                    if let Ok(meta) = self.read_object_meta(&obj_id) {
                        children.push(meta);
                    }
                }
                if hr == S_FALSE {
                    break;
                }
            }
            Ok(children)
        }

        fn read_object_meta(&self, object_id: &str) -> Result<WpdChild> {
            let h_obj = HSTRING::from(object_id);
            let vals = unsafe { self.properties.GetValues(&h_obj, &self.meta_keys) }
                .map_err(|e| LierError::Protocol(format!("WPD GetValues '{object_id}': {e}")))?;

            let orig = unsafe { vals.GetStringValue(&WPD_OBJECT_ORIGINAL_FILE_NAME) }
                .ok()
                .map(|p| {
                    let _g = CoMemPwstr(p);
                    pwstr_to_string(p)
                })
                .filter(|s| !s.trim().is_empty());

            let name = orig.unwrap_or_else(|| {
                unsafe { vals.GetStringValue(&WPD_OBJECT_NAME) }
                    .ok()
                    .map(|p| {
                        let _g = CoMemPwstr(p);
                        pwstr_to_string(p)
                    })
                    .unwrap_or_default()
            });

            let ctype: GUID =
                unsafe { vals.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE) }.unwrap_or(GUID::zeroed());
            let is_dir =
                ctype == WPD_CONTENT_TYPE_FOLDER || ctype == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT;
            let size = unsafe { vals.GetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE) }.unwrap_or(0);
            let mtime = read_wpd_mtime(&vals);

            Ok(WpdChild {
                object_id: object_id.to_string(),
                name,
                is_dir,
                size,
                mtime,
            })
        }

        /// Resolve subpath starting from `DEVICE`.
        /// If the first segment does not match a top-level storage, and the device has
        /// exactly one storage object, automatically descend into that storage first so
        /// users can pass either `Internal shared storage/Download` or just `Download`.
        fn resolve_dir(&self, segments: &[String], create_missing: bool) -> Result<Option<String>> {
            let mut cur_id = pwstr_to_string(PWSTR(WPD_DEVICE_OBJECT_ID.as_ptr() as *mut u16));
            if cur_id.is_empty() {
                cur_id = "DEVICE".to_string();
            }
            if segments.is_empty() {
                return Ok(Some(cur_id));
            }

            let mut idx = 0usize;
            let top_children = self.list_children(&cur_id)?;
            if let Some(matched) = find_child_ci(&top_children, &segments[0]) {
                if !matched.is_dir {
                    return Err(LierError::Protocol(format!(
                        "MTP path component '{}' is a file, not a folder",
                        segments[0]
                    )));
                }
                cur_id = matched.object_id.clone();
                idx = 1;
            } else {
                let storages: Vec<&WpdChild> = top_children.iter().filter(|c| c.is_dir).collect();
                if storages.len() == 1 {
                    cur_id = storages[0].object_id.clone();
                } else {
                    return Ok(None);
                }
            }

            for seg in &segments[idx..] {
                let children = self.list_children(&cur_id)?;
                if let Some(found) = find_child_ci(&children, seg) {
                    if !found.is_dir {
                        return Err(LierError::Protocol(format!(
                            "MTP path component '{seg}' is a file, not a folder"
                        )));
                    }
                    cur_id = found.object_id.clone();
                } else if create_missing {
                    cur_id = self.create_folder(&cur_id, seg)?;
                } else {
                    return Ok(None);
                }
            }
            Ok(Some(cur_id))
        }

        fn create_folder(&self, parent_id: &str, name: &str) -> Result<String> {
            let vals: IPortableDeviceValues =
                unsafe { CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER) }
                    .map_err(|e| LierError::Protocol(format!("Create WPD folder values: {e}")))?;
            unsafe {
                vals.SetStringValue(&WPD_OBJECT_PARENT_ID, &HSTRING::from(parent_id))
                    .map_err(|e| LierError::Protocol(format!("WPD SetParent: {e}")))?;
                vals.SetStringValue(&WPD_OBJECT_NAME, &HSTRING::from(name))
                    .map_err(|e| LierError::Protocol(format!("WPD SetName: {e}")))?;
                vals.SetGuidValue(&WPD_OBJECT_CONTENT_TYPE, &WPD_CONTENT_TYPE_FOLDER)
                    .map_err(|e| LierError::Protocol(format!("WPD SetFolderType: {e}")))?;
            }
            let mut new_id = PWSTR::null();
            unsafe {
                self.content
                    .CreateObjectWithPropertiesOnly(&vals, &mut new_id)
            }
            .map_err(|e| LierError::Protocol(format!("WPD CreateFolder '{name}': {e}")))?;
            let guard = CoMemPwstr(new_id);
            Ok(pwstr_to_string(guard.0))
        }

        fn download_bytes(&self, object_id: &str) -> Result<Vec<u8>> {
            let h_obj = HSTRING::from(object_id);
            let mut opt_buf = 0u32;
            let mut stream_opt: Option<IStream> = None;
            unsafe {
                self.resources.GetStream(
                    &h_obj,
                    &WPD_RESOURCE_DEFAULT,
                    STGM_READ.0,
                    &mut opt_buf,
                    &mut stream_opt,
                )
            }
            .map_err(|e| LierError::Protocol(format!("WPD GetStream '{object_id}': {e}")))?;

            let stream = stream_opt
                .ok_or_else(|| LierError::Protocol("WPD GetStream returned null stream".into()))?;
            let chunk_size = (opt_buf as usize).clamp(4096, 256 * 1024);
            let mut buf = vec![0u8; chunk_size];
            let mut out = Vec::new();
            loop {
                let mut read = 0u32;
                let hr = unsafe {
                    stream.Read(
                        buf.as_mut_ptr() as *mut c_void,
                        buf.len() as u32,
                        Some(&mut read),
                    )
                };
                if hr.is_err() {
                    return Err(LierError::Protocol(format!(
                        "WPD IStream Read failed: 0x{:08X}",
                        hr.0 as u32
                    )));
                }
                if read == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..read as usize]);
            }
            Ok(out)
        }

        fn download_to_file(
            &self,
            object_id: &str,
            local_dest: &Path,
            control: &TransferControl,
        ) -> Result<()> {
            if control.is_cancelled() {
                return Err(LierError::Protocol("Transfer cancelled".into()));
            }
            let h_obj = HSTRING::from(object_id);
            let mut opt_buf = 0u32;
            let mut stream_opt: Option<IStream> = None;
            unsafe {
                self.resources.GetStream(
                    &h_obj,
                    &WPD_RESOURCE_DEFAULT,
                    STGM_READ.0,
                    &mut opt_buf,
                    &mut stream_opt,
                )
            }
            .map_err(|e| LierError::Protocol(format!("WPD GetStream '{object_id}': {e}")))?;

            let stream = stream_opt
                .ok_or_else(|| LierError::Protocol("WPD GetStream returned null stream".into()))?;

            if let Some(parent) = local_dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let tmp = local_dest.with_extension("liersync_part");
            {
                let mut out = File::create(&tmp)?;
                let chunk_size = (opt_buf as usize).clamp(4096, 256 * 1024);
                let mut buf = vec![0u8; chunk_size];
                loop {
                    if control.is_cancelled() {
                        drop(out);
                        let _ = fs::remove_file(&tmp);
                        return Err(LierError::Protocol("Transfer cancelled".into()));
                    }
                    let mut read = 0u32;
                    let hr = unsafe {
                        stream.Read(
                            buf.as_mut_ptr() as *mut c_void,
                            buf.len() as u32,
                            Some(&mut read),
                        )
                    };
                    if hr.is_err() {
                        drop(out);
                        let _ = fs::remove_file(&tmp);
                        return Err(LierError::Protocol(format!(
                            "WPD IStream Read failed: 0x{:08X}",
                            hr.0 as u32
                        )));
                    }
                    if read == 0 {
                        break;
                    }
                    out.write_all(&buf[..read as usize])?;
                }
                out.flush()?;
            }
            if local_dest.exists() {
                let _ = fs::remove_file(local_dest);
            }
            fs::rename(&tmp, local_dest)?;
            Ok(())
        }

        fn upload_from_file(
            &self,
            parent_id: &str,
            file_name: &str,
            local_src: &Path,
            control: &TransferControl,
        ) -> Result<()> {
            if control.is_cancelled() {
                return Err(LierError::Protocol("Transfer cancelled".into()));
            }
            let file_size = fs::metadata(local_src)?.len();

            let vals: IPortableDeviceValues =
                unsafe { CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER) }
                    .map_err(|e| LierError::Protocol(format!("Create WPD file values: {e}")))?;
            unsafe {
                vals.SetStringValue(&WPD_OBJECT_PARENT_ID, &HSTRING::from(parent_id))
                    .map_err(|e| LierError::Protocol(format!("WPD SetParent: {e}")))?;
                vals.SetStringValue(&WPD_OBJECT_ORIGINAL_FILE_NAME, &HSTRING::from(file_name))
                    .map_err(|e| LierError::Protocol(format!("WPD SetOriginalName: {e}")))?;
                vals.SetStringValue(&WPD_OBJECT_NAME, &HSTRING::from(file_name))
                    .map_err(|e| LierError::Protocol(format!("WPD SetName: {e}")))?;
                vals.SetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE, file_size)
                    .map_err(|e| LierError::Protocol(format!("WPD SetSize: {e}")))?;
            }

            let mut stream_opt: Option<IStream> = None;
            let mut opt_buf = 0u32;
            let mut cookie = PWSTR::null();
            unsafe {
                self.content.CreateObjectWithPropertiesAndData(
                    &vals,
                    &mut stream_opt,
                    &mut opt_buf,
                    &mut cookie,
                )
            }
            .map_err(|e| LierError::Protocol(format!("WPD CreateObject '{file_name}': {e}")))?;
            let _cookie_guard = CoMemPwstr(cookie);

            let stream = stream_opt.ok_or_else(|| {
                LierError::Protocol("WPD CreateObject returned null stream".into())
            })?;
            let chunk_size = if opt_buf == 0 {
                MTP_CHUNK_BYTES
            } else {
                (opt_buf as usize).clamp(4096, 256 * 1024)
            };

            let mut file = File::open(local_src)?;
            let mut buf = vec![0u8; chunk_size];
            loop {
                if control.is_cancelled() {
                    return Err(LierError::Protocol("Transfer cancelled".into()));
                }
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                let mut offset = 0usize;
                while offset < n {
                    let mut written = 0u32;
                    let hr = unsafe {
                        stream.Write(
                            buf[offset..n].as_ptr() as *const c_void,
                            (n - offset) as u32,
                            Some(&mut written),
                        )
                    };
                    if hr.is_err() || written == 0 {
                        return Err(LierError::Protocol(format!(
                            "WPD IStream Write failed: 0x{:08X}",
                            hr.0 as u32
                        )));
                    }
                    offset += written as usize;
                }
            }

            unsafe { stream.Commit(STGC_DEFAULT) }.map_err(|e| {
                LierError::Protocol(format!("WPD IStream Commit '{file_name}': {e}"))
            })?;
            Ok(())
        }

        fn delete_object(&self, object_id: &str) -> Result<()> {
            let helper: IPortableDeviceValues =
                unsafe { CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER) }
                    .map_err(|e| LierError::Protocol(format!("Create WPD delete helper: {e}")))?;
            unsafe {
                helper
                    .SetStringValue(&WPD_OBJECT_ID, &HSTRING::from(object_id))
                    .map_err(|e| LierError::Protocol(format!("Set WPD_OBJECT_ID: {e}")))?;
            }
            let mut pv: PROPVARIANT = unsafe { helper.GetValue(&WPD_OBJECT_ID) }
                .map_err(|e| LierError::Protocol(format!("Get PROPVARIANT WPD_OBJECT_ID: {e}")))?;

            let ids: IPortableDevicePropVariantCollection = unsafe {
                CoCreateInstance(
                    &PortableDevicePropVariantCollection,
                    None,
                    CLSCTX_INPROC_SERVER,
                )
            }
            .map_err(|e| LierError::Protocol(format!("Create PropVariantCollection: {e}")))?;
            let add_res = unsafe { ids.Add(&pv) };
            unsafe {
                let _ = PropVariantClear(&mut pv);
            }
            add_res.map_err(|e| LierError::Protocol(format!("Add WPD delete id: {e}")))?;

            unsafe {
                self.content.Delete(
                    PORTABLE_DEVICE_DELETE_NO_RECURSION.0 as u32,
                    &ids,
                    std::ptr::null_mut(),
                )
            }
            .map_err(|e| LierError::Protocol(format!("WPD Delete '{object_id}': {e}")))?;
            Ok(())
        }

        fn scan_tree(
            &self,
            root_obj_id: &str,
            compute_hash: bool,
        ) -> Result<(
            String,
            BTreeMap<String, FolderFileInfo>,
            BTreeMap<String, String>,
        )> {
            let mut files = BTreeMap::new();
            let mut obj_ids = BTreeMap::new();
            let mut stack = vec![(root_obj_id.to_string(), String::new())];

            while let Some((dir_id, prefix)) = stack.pop() {
                for child in self.list_children(&dir_id)? {
                    if child.name.is_empty() || is_internal_sync_artifact(&child.name) {
                        continue;
                    }
                    let rel = if prefix.is_empty() {
                        child.name.clone()
                    } else {
                        format!("{prefix}/{}", child.name)
                    };
                    if child.is_dir {
                        stack.push((child.object_id, rel));
                    } else {
                        let file_hash = if compute_hash {
                            let bytes = self.download_bytes(&child.object_id)?;
                            Some(hash_bytes(&bytes))
                        } else {
                            None
                        };
                        obj_ids.insert(rel.clone(), child.object_id);
                        files.insert(
                            rel.clone(),
                            FolderFileInfo {
                                rel_path: rel,
                                size: child.size,
                                mtime: child.mtime,
                                file_hash,
                            },
                        );
                    }
                }
            }

            let mut hasher = Sha256::new();
            for (rel, info) in &files {
                hasher.update(rel.as_bytes());
                hasher.update(info.size.to_le_bytes());
                hasher.update(info.mtime.to_le_bytes());
            }
            Ok((hex_encode(&hasher.finalize()), files, obj_ids))
        }

        fn ensure_parent_dir(&self, root_obj_id: &str, rel_file: &str) -> Result<(String, String)> {
            let clean = rel_file.replace('\\', "/");
            let parts: Vec<&str> = clean.split('/').filter(|s| !s.is_empty()).collect();
            let Some((&file_name, dirs)) = parts.split_last() else {
                return Err(LierError::Protocol(format!(
                    "Empty MTP relative path '{rel_file}'"
                )));
            };
            let mut cur_id = root_obj_id.to_string();
            for dir_name in dirs {
                let children = self.list_children(&cur_id)?;
                if let Some(found) = find_child_ci(&children, dir_name) {
                    if !found.is_dir {
                        return Err(LierError::Protocol(format!(
                            "Cannot create folder '{dir_name}': file exists on MTP device"
                        )));
                    }
                    cur_id = found.object_id.clone();
                } else {
                    cur_id = self.create_folder(&cur_id, dir_name)?;
                }
            }
            Ok((cur_id, file_name.to_string()))
        }
    }

    struct WpdChild {
        object_id: String,
        name: String,
        is_dir: bool,
        size: u64,
        mtime: i64,
    }

    fn find_child_ci<'a>(children: &'a [WpdChild], name: &str) -> Option<&'a WpdChild> {
        children
            .iter()
            .find(|c| c.name == name)
            .or_else(|| children.iter().find(|c| c.name.eq_ignore_ascii_case(name)))
    }

    fn read_wpd_mtime(vals: &IPortableDeviceValues) -> i64 {
        let Ok(mut pv) = (unsafe { vals.GetValue(&WPD_OBJECT_DATE_MODIFIED) }) else {
            return 0;
        };
        let ts = unsafe {
            if pv.Anonymous.Anonymous.vt == VT_DATE {
                let ole_days = pv.Anonymous.Anonymous.Anonymous.date;
                // OLE Automation epoch starts 1899-12-30; Unix epoch is 25569.0 days later.
                ((ole_days - 25569.0) * 86400.0).round() as i64
            } else {
                0
            }
        };
        unsafe {
            let _ = PropVariantClear(&mut pv);
        }
        ts
    }

    pub fn compare_folders(
        local_dir: &Path,
        device_id: &str,
        mtp_subpath: &str,
        compute_hash: bool,
        preset: SyncPreset,
    ) -> Result<ComparisonResult> {
        let (left_hash, mut left_files) = scan_folder(local_dir, compute_hash)?;
        let handle = WpdHandle::open(device_id)?;
        let segments = normalize_mtp_segments(mtp_subpath);
        let (right_hash, right_files) = match handle.resolve_dir(&segments, false)? {
            Some(root_obj_id) => {
                let (h, mut f, obj_ids) = handle.scan_tree(&root_obj_id, compute_hash)?;
                if !compute_hash {
                    let (l_cands, r_cands) = find_size_matched_candidate_paths(&left_files, &f);
                    for rel in l_cands {
                        if let Ok(full) = safe_join_rel(local_dir, &rel)
                            && let Ok(hash_val) = hash_file(&full)
                            && let Some(info) = left_files.get_mut(&rel)
                        {
                            info.file_hash = Some(hash_val);
                        }
                    }
                    for rel in r_cands {
                        if let Some(obj_id) = obj_ids.get(&rel)
                            && let Ok(bytes) = handle.download_bytes(obj_id)
                            && let Some(info) = f.get_mut(&rel)
                        {
                            info.file_hash = Some(hash_bytes(&bytes));
                        }
                    }
                }
                (h, f)
            }
            None => (hash_bytes(b"empty"), BTreeMap::new()),
        };

        let label = if segments.is_empty() {
            "mtp://".to_string()
        } else {
            format!("mtp://{}", segments.join("/"))
        };

        Ok(compare_folder_maps(
            &local_dir.display().to_string(),
            &left_hash,
            &left_files,
            &label,
            &right_hash,
            &right_files,
            preset,
        ))
    }

    pub fn execute_sync<F>(
        local_dir: &Path,
        device_id: &str,
        mtp_subpath: &str,
        items: &[ComparisonItem],
        control: &TransferControl,
        mut on_progress: F,
    ) -> Result<FolderSyncReport>
    where
        F: FnMut(FolderSyncProgress),
    {
        let actionable: Vec<&ComparisonItem> = items
            .iter()
            .filter(|i| i.action != SyncAction::Skip)
            .collect();
        let total_items = actionable.len();
        let total_bytes: u64 = actionable
            .iter()
            .map(|i| {
                i.left
                    .as_ref()
                    .map(|f| f.size)
                    .or_else(|| i.right.as_ref().map(|f| f.size))
                    .unwrap_or(0)
            })
            .sum();

        let mut report = FolderSyncReport {
            skipped: items.len().saturating_sub(total_items),
            ..Default::default()
        };
        if actionable.is_empty() {
            return Ok(report);
        }

        let handle = WpdHandle::open(device_id)?;
        let segments = normalize_mtp_segments(mtp_subpath);
        let root_obj_id = handle.resolve_dir(&segments, true)?.ok_or_else(|| {
            LierError::Protocol(format!("MTP target folder not found: {mtp_subpath}"))
        })?;
        let (_, _, mut obj_ids) = handle.scan_tree(&root_obj_id, false)?;
        let mut bytes_done = 0u64;

        for (idx, item) in actionable.iter().enumerate() {
            if control.is_cancelled() {
                return Err(LierError::Protocol("Transfer cancelled".into()));
            }
            while control.is_paused() {
                if control.is_cancelled() {
                    return Err(LierError::Protocol("Transfer cancelled".into()));
                }
                std::thread::sleep(std::time::Duration::from_millis(120));
            }

            let eff = resolve_effective_action(item);
            on_progress(FolderSyncProgress {
                done_items: idx,
                total_items,
                current_path: item.rel_path.clone(),
                bytes_done,
                total_bytes,
            });

            match eff {
                SyncAction::CopyLeftToRight => {
                    let local_path = safe_join_rel(local_dir, &item.rel_path)?;
                    if local_path.is_file() {
                        if let Some(existing_id) = obj_ids.remove(&item.rel_path) {
                            handle.delete_object(&existing_id)?;
                        }
                        let (parent_id, file_name) =
                            handle.ensure_parent_dir(&root_obj_id, &item.rel_path)?;
                        handle.upload_from_file(&parent_id, &file_name, &local_path, control)?;
                        bytes_done += item.left.as_ref().map(|f| f.size).unwrap_or(0);
                        report.copied_left_to_right += 1;
                    }
                }
                SyncAction::CopyRightToLeft => {
                    let local_path = safe_join_rel(local_dir, &item.rel_path)?;
                    let obj_id = obj_ids.get(&item.rel_path).ok_or_else(|| {
                        LierError::Protocol(format!("MTP object missing: {}", item.rel_path))
                    })?;
                    handle.download_to_file(obj_id, &local_path, control)?;
                    bytes_done += item.right.as_ref().map(|f| f.size).unwrap_or(0);
                    report.copied_right_to_left += 1;
                }
                SyncAction::DeleteLeft => {
                    let local_path = safe_join_rel(local_dir, &item.rel_path)?;
                    if local_path.exists() {
                        fs::remove_file(&local_path)?;
                        report.deleted_left += 1;
                    }
                }
                SyncAction::DeleteRight => {
                    if let Some(obj_id) = obj_ids.remove(&item.rel_path) {
                        handle.delete_object(&obj_id)?;
                        report.deleted_right += 1;
                    }
                }
                SyncAction::MoveRight => {
                    let local_path = safe_join_rel(local_dir, &item.rel_path)?;
                    if local_path.is_file() {
                        if let Some(existing_id) = obj_ids.remove(&item.rel_path) {
                            handle.delete_object(&existing_id)?;
                        }
                        let (parent_id, file_name) =
                            handle.ensure_parent_dir(&root_obj_id, &item.rel_path)?;
                        handle.upload_from_file(&parent_id, &file_name, &local_path, control)?;
                        if let Some(ref legacy_rel) = item.legacy_right_path
                            && let Some(old_id) = obj_ids.remove(legacy_rel)
                        {
                            let _ = handle.delete_object(&old_id);
                        }
                        bytes_done += item.left.as_ref().map(|f| f.size).unwrap_or(0);
                        report.moved_right += 1;
                    }
                }
                SyncAction::KeepBoth => {
                    let local_path = safe_join_rel(local_dir, &item.rel_path)?;
                    if local_path.exists()
                        && let Some(conflict_path) = create_conflict_copy(&local_path)?
                    {
                        let conflict_rel = conflict_path
                            .strip_prefix(local_dir)
                            .map(|p| p.to_string_lossy().replace('\\', "/"))
                            .unwrap_or_else(|_| item.rel_path.clone());
                        let (parent_id, file_name) =
                            handle.ensure_parent_dir(&root_obj_id, &conflict_rel)?;
                        handle.upload_from_file(&parent_id, &file_name, &conflict_path, control)?;
                    }
                    if let Some(obj_id) = obj_ids.get(&item.rel_path) {
                        handle.download_to_file(obj_id, &local_path, control)?;
                    }
                    bytes_done += item.right.as_ref().map(|f| f.size).unwrap_or(0);
                    report.conflicts_kept_both += 1;
                }
                SyncAction::Skip | SyncAction::KeepNewer => {
                    report.skipped += 1;
                }
            }
        }

        on_progress(FolderSyncProgress {
            done_items: total_items,
            total_items,
            current_path: String::new(),
            bytes_done: total_bytes,
            total_bytes,
        });
        Ok(report)
    }

    pub fn send_quick<F>(
        device_id: &str,
        mtp_subpath: &str,
        paths: &[PathBuf],
        control: &TransferControl,
        mut on_progress: F,
    ) -> Result<usize>
    where
        F: FnMut(TransferProgress),
    {
        if control.is_cancelled() {
            return Err(LierError::Cancelled);
        }
        let items = expand_paths_for_send(paths)?;
        if items.is_empty() {
            return Ok(0);
        }
        let total_files = items.len();
        let total_bytes: u64 = items.iter().map(|i| i.size).sum();

        let handle = WpdHandle::open(device_id)?;
        let segments = normalize_mtp_segments(mtp_subpath);
        let root_obj_id = handle.resolve_dir(&segments, true)?.ok_or_else(|| {
            LierError::Protocol(format!("MTP target folder not found: {mtp_subpath}"))
        })?;
        let (_, _, mut obj_ids) = handle.scan_tree(&root_obj_id, false)?;
        let mut sent_bytes_all = 0u64;

        for (idx, item) in items.iter().enumerate() {
            if control.is_cancelled() {
                return Err(LierError::Cancelled);
            }
            while control.is_paused() {
                if control.is_cancelled() {
                    return Err(LierError::Cancelled);
                }
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
            on_progress(TransferProgress {
                file_index: idx + 1,
                total_files,
                file_sent_bytes: 0,
                file_total_bytes: item.size,
                total_sent_bytes: sent_bytes_all,
                total_bytes,
                rel_path: item.rel_path.clone(),
            });
            if let Some(existing_id) = obj_ids.remove(&item.rel_path) {
                let _ = handle.delete_object(&existing_id);
            }
            let (parent_id, file_name) = handle.ensure_parent_dir(&root_obj_id, &item.rel_path)?;
            handle.upload_from_file(&parent_id, &file_name, &item.abs_path, control)?;
            sent_bytes_all += item.size;
            on_progress(TransferProgress {
                file_index: idx + 1,
                total_files,
                file_sent_bytes: item.size,
                file_total_bytes: item.size,
                total_sent_bytes: sent_bytes_all,
                total_bytes,
                rel_path: item.rel_path.clone(),
            });
        }

        Ok(total_files)
    }

    pub fn pull_quick<F>(
        device_id: &str,
        mtp_subpath: &str,
        receive_dir: &Path,
        control: &TransferControl,
        mut on_progress: F,
    ) -> Result<Vec<(String, PathBuf, u64)>>
    where
        F: FnMut(TransferProgress),
    {
        if control.is_cancelled() {
            return Err(LierError::Cancelled);
        }
        fs::create_dir_all(receive_dir)?;
        let handle = WpdHandle::open(device_id)?;
        let segments = normalize_mtp_segments(mtp_subpath);
        let Some(root_obj_id) = handle.resolve_dir(&segments, false)? else {
            return Ok(Vec::new());
        };
        let (_, files, obj_ids) = handle.scan_tree(&root_obj_id, false)?;
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let total_files = files.len();
        let total_bytes: u64 = files.values().map(|f| f.size).sum();
        let mut done_bytes = 0u64;
        let mut pulled = Vec::with_capacity(total_files);

        for (idx, (rel, info)) in files.iter().enumerate() {
            if control.is_cancelled() {
                return Err(LierError::Cancelled);
            }
            while control.is_paused() {
                if control.is_cancelled() {
                    return Err(LierError::Cancelled);
                }
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
            let Some(obj_id) = obj_ids.get(rel) else {
                continue;
            };
            on_progress(TransferProgress {
                file_index: idx + 1,
                total_files,
                file_sent_bytes: 0,
                file_total_bytes: info.size,
                total_sent_bytes: done_bytes,
                total_bytes,
                rel_path: rel.clone(),
            });
            let candidate = safe_join_rel(receive_dir, rel)?;
            let dest = unique_mtp_dest(&candidate);
            handle.download_to_file(obj_id, &dest, control)?;
            done_bytes += info.size;
            on_progress(TransferProgress {
                file_index: idx + 1,
                total_files,
                file_sent_bytes: info.size,
                file_total_bytes: info.size,
                total_sent_bytes: done_bytes,
                total_bytes,
                rel_path: rel.clone(),
            });
            pulled.push((rel.clone(), dest, info.size));
        }

        Ok(pulled)
    }

    pub fn archive_files(
        local_dir: &Path,
        device_id: &str,
        mtp_subpath: &str,
        rel_paths: &[String],
        archive_stamp: &str,
    ) -> Result<usize> {
        if rel_paths.is_empty() {
            return Ok(0);
        }
        let handle = WpdHandle::open(device_id)?;
        let segments = normalize_mtp_segments(mtp_subpath);
        let Some(root_obj_id) = handle.resolve_dir(&segments, false)? else {
            return Ok(0);
        };
        let (_, _, obj_ids) = handle.scan_tree(&root_obj_id, false)?;
        let archive_root = local_dir.join(".liersync-archive").join(archive_stamp);
        let ctrl = TransferControl::new();
        let mut archived = 0usize;
        for rel in rel_paths {
            if let Some(obj_id) = obj_ids.get(rel)
                && let Ok(dest) = safe_join_rel(&archive_root, rel)
                && handle.download_to_file(obj_id, &dest, &ctrl).is_ok()
                && handle.delete_object(obj_id).is_ok()
            {
                archived += 1;
            }
        }
        Ok(archived)
    }

    fn unique_mtp_dest(candidate: &Path) -> PathBuf {
        if !candidate.exists() {
            return candidate.to_path_buf();
        }
        let parent = candidate.parent().unwrap_or_else(|| Path::new("."));
        let stem = candidate
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("file");
        let ext = candidate.extension().and_then(|e| e.to_str());
        for i in 1..10_000 {
            let name = match ext {
                Some(e) => format!("{stem} ({i}).{e}"),
                None => format!("{stem} ({i})"),
            };
            let next = parent.join(name);
            if !next.exists() {
                return next;
            }
        }
        parent.join(format!("{}_{stem}", uuid::Uuid::new_v4()))
    }
}

/// Enumerate connected MTP/WPD devices (phones, tablets, media players) over USB.
pub fn list_mtp_devices() -> Result<Vec<MtpDeviceInfo>> {
    #[cfg(windows)]
    {
        win_wpd::list_devices()
    }
    #[cfg(not(windows))]
    {
        Ok(Vec::new())
    }
}

/// Compare a local directory against a folder on a connected USB MTP device.
pub fn compare_folders_mtp(
    local_dir: &Path,
    device_id: &str,
    mtp_subpath: &str,
    compute_hash: bool,
    preset: SyncPreset,
) -> Result<ComparisonResult> {
    #[cfg(windows)]
    {
        win_wpd::compare_folders(local_dir, device_id, mtp_subpath, compute_hash, preset)
    }
    #[cfg(not(windows))]
    {
        let _ = (local_dir, device_id, mtp_subpath, compute_hash, preset);
        Err(LierError::Protocol(
            "USB MTP folder sync is currently supported on Windows hosts only".into(),
        ))
    }
}

/// Execute planned folder sync actions between a local directory and a USB MTP device.
pub fn execute_sync_mtp<F>(
    local_dir: &Path,
    device_id: &str,
    mtp_subpath: &str,
    items: &[ComparisonItem],
    control: &TransferControl,
    on_progress: F,
) -> Result<FolderSyncReport>
where
    F: FnMut(FolderSyncProgress),
{
    #[cfg(windows)]
    {
        win_wpd::execute_sync(
            local_dir,
            device_id,
            mtp_subpath,
            items,
            control,
            on_progress,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (
            local_dir,
            device_id,
            mtp_subpath,
            items,
            control,
            on_progress,
        );
        Err(LierError::Protocol(
            "USB MTP folder sync is currently supported on Windows hosts only".into(),
        ))
    }
}

/// Send queued files/folders directly to a connected USB MTP device.
pub fn send_quick_mtp_controlled<F>(
    device_id: &str,
    mtp_subpath: &str,
    paths: &[PathBuf],
    control: &TransferControl,
    on_progress: F,
) -> Result<usize>
where
    F: FnMut(TransferProgress),
{
    #[cfg(windows)]
    {
        win_wpd::send_quick(device_id, mtp_subpath, paths, control, on_progress)
    }
    #[cfg(not(windows))]
    {
        let _ = (device_id, mtp_subpath, paths, control, on_progress);
        Err(LierError::Protocol(
            "USB MTP transfer is currently supported on Windows hosts only".into(),
        ))
    }
}

/// Download files from a USB MTP device folder into `receive_dir`.
pub fn pull_quick_mtp_controlled<F>(
    device_id: &str,
    mtp_subpath: &str,
    receive_dir: &Path,
    control: &TransferControl,
    on_progress: F,
) -> Result<Vec<(String, PathBuf, u64)>>
where
    F: FnMut(TransferProgress),
{
    #[cfg(windows)]
    {
        win_wpd::pull_quick(device_id, mtp_subpath, receive_dir, control, on_progress)
    }
    #[cfg(not(windows))]
    {
        let _ = (device_id, mtp_subpath, receive_dir, control, on_progress);
        Err(LierError::Protocol(
            "USB MTP transfer is currently supported on Windows hosts only".into(),
        ))
    }
}

/// Archive extra MTP files into `<local_dir>/.liersync-archive/<stamp>/` before removing them from the device.
pub fn archive_mtp_files(
    local_dir: &Path,
    device_id: &str,
    mtp_subpath: &str,
    rel_paths: &[String],
    archive_stamp: &str,
) -> Result<usize> {
    #[cfg(windows)]
    {
        win_wpd::archive_files(local_dir, device_id, mtp_subpath, rel_paths, archive_stamp)
    }
    #[cfg(not(windows))]
    {
        let _ = (local_dir, device_id, mtp_subpath, rel_paths, archive_stamp);
        Err(LierError::Protocol(
            "USB MTP transfer is currently supported on Windows hosts only".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mtp_path_normalization_and_display_label_work() {
        assert_eq!(
            normalize_mtp_segments("\\Internal shared storage\\Download\\./Sync/"),
            vec![
                "Internal shared storage".to_string(),
                "Download".to_string(),
                "Sync".to_string()
            ]
        );
        assert!(normalize_mtp_segments(" / \\ . ").is_empty());

        let dev = MtpDeviceInfo {
            device_id: "dev1".into(),
            friendly_name: "Pixel 8".into(),
            manufacturer: "Google".into(),
            description: "MTP Device".into(),
        };
        assert_eq!(dev.display_label(), "Google — Pixel 8");
    }

    #[cfg(windows)]
    #[test]
    fn list_mtp_devices_does_not_fail_when_usb_empty() {
        let res = list_mtp_devices();
        assert!(res.is_ok());
    }
}
