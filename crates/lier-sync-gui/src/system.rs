// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only

use std::path::{Path, PathBuf};
use std::process::Stdio;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn open_in_os(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", &path.to_string_lossy()])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

pub fn reveal_in_os(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .stdin(Stdio::null())
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let target = path.parent().unwrap_or(path);
        let _ = std::process::Command::new("xdg-open").arg(target).spawn();
    }
}

#[cfg(target_os = "windows")]
pub fn windows_sendto_lnk_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(appdata)
            .join("Microsoft\\Windows\\SendTo")
            .join("LierSync.lnk"),
    )
}

#[cfg(not(target_os = "windows"))]
pub fn windows_sendto_lnk_path() -> Option<PathBuf> {
    None
}

pub fn is_windows_sendto_installed() -> bool {
    windows_sendto_lnk_path()
        .map(|p| p.exists())
        .unwrap_or(false)
}

#[cfg(target_os = "windows")]
pub fn install_windows_sendto() -> std::result::Result<PathBuf, String> {
    use std::os::windows::process::CommandExt;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let lnk_path = windows_sendto_lnk_path().ok_or_else(|| "APPDATA is not set".to_string())?;
    if let Some(parent) = lnk_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let esc = |s: &str| s.replace('\'', "''");
    let exe_str = exe.to_string_lossy();
    let work_dir = exe.parent().unwrap_or(Path::new(".")).to_string_lossy();
    let script = format!(
        "$ws = New-Object -ComObject WScript.Shell; \
         $s = $ws.CreateShortcut('{}'); \
         $s.TargetPath = '{}'; \
         $s.Arguments = '--send'; \
         $s.WorkingDirectory = '{}'; \
         $s.IconLocation = '{},0'; \
         $s.Description = 'Send via LierSync'; \
         $s.Save()",
        esc(&lnk_path.to_string_lossy()),
        esc(&exe_str),
        esc(&work_dir),
        esc(&exe_str),
    );

    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(stderr.trim().to_string());
    }
    Ok(lnk_path)
}

#[cfg(not(target_os = "windows"))]
pub fn install_windows_sendto() -> std::result::Result<PathBuf, String> {
    Err("SendTo shortcut is only supported on Windows".to_string())
}

#[cfg(target_os = "windows")]
pub fn uninstall_windows_sendto() -> std::result::Result<(), String> {
    if let Some(lnk_path) = windows_sendto_lnk_path() {
        if lnk_path.exists() {
            std::fs::remove_file(&lnk_path).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
pub fn uninstall_windows_sendto() -> std::result::Result<(), String> {
    Err("SendTo shortcut is only supported on Windows".to_string())
}

#[cfg(target_os = "windows")]
fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Enable or disable OS autostart directly via Win32 Registry API (no child process, never blocks UI).
#[cfg(target_os = "windows")]
pub fn set_autostart(enabled: bool) -> std::result::Result<(), String> {
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
        RegCreateKeyExW, RegDeleteValueW, RegSetValueExW,
    };

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let subkey = to_wide_null(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let value_name = to_wide_null("LierSync");
    let mut hkey: HKEY = std::ptr::null_mut();

    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut hkey,
            std::ptr::null_mut(),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!("RegCreateKeyExW failed with code {status}"));
    }

    let op_res = if enabled {
        let cmd_line = format!("\"{}\" --minimized", exe.display());
        let wide_val = to_wide_null(&cmd_line);
        let byte_len = u32::try_from(wide_val.len() * std::mem::size_of::<u16>())
            .map_err(|_| "Autostart path too long".to_string())?;
        let st = unsafe {
            RegSetValueExW(
                hkey,
                value_name.as_ptr(),
                0,
                REG_SZ,
                wide_val.as_ptr() as *const u8,
                byte_len,
            )
        };
        if st == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("RegSetValueExW failed with code {st}"))
        }
    } else {
        let st = unsafe { RegDeleteValueW(hkey, value_name.as_ptr()) };
        if st == ERROR_SUCCESS || st == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(format!("RegDeleteValueW failed with code {st}"))
        }
    };

    unsafe {
        RegCloseKey(hkey);
    }
    op_res
}

#[cfg(not(target_os = "windows"))]
pub fn set_autostart(enabled: bool) -> std::result::Result<(), String> {
    let autostart_dir = dirs::config_dir()
        .ok_or_else(|| "Cannot resolve config_dir".to_string())?
        .join("autostart");
    let desktop_file = autostart_dir.join("liersync.desktop");
    if enabled {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&autostart_dir).map_err(|e| e.to_string())?;
        let content = format!(
            "[Desktop Entry]\nType=Application\nName=LierSync\nExec=\"{}\" --minimized\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        );
        std::fs::write(&desktop_file, content).map_err(|e| e.to_string())?;
    } else if desktop_file.exists() {
        let _ = std::fs::remove_file(&desktop_file);
    }
    Ok(())
}

pub fn send_os_notification(title: &str, body: &str) {
    let title = title.to_string();
    let body = body.to_string();
    std::thread::spawn(move || {
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            let esc = |s: &str| s.replace('\'', "''").replace(['\r', '\n'], " ");
            let script = format!(
                "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null; \
                 $xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
                 $nodes = $xml.GetElementsByTagName('text'); \
                 $nodes.Item(0).AppendChild($xml.CreateTextNode('{}')) > $null; \
                 $nodes.Item(1).AppendChild($xml.CreateTextNode('{}')) > $null; \
                 $toast = [Windows.UI.Notifications.ToastNotification]::new($xml); \
                 [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('LierSync').Show($toast)",
                esc(&title),
                esc(&body)
            );
            let _ = std::process::Command::new("powershell")
                .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .output();
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = std::process::Command::new("notify-send")
                .args([&title, &body])
                .output();
        }
    });
}

#[cfg(target_os = "windows")]
pub struct SingleInstanceGuard {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(not(target_os = "windows"))]
pub struct SingleInstanceGuard {
    _lock: std::net::TcpListener,
}

impl SingleInstanceGuard {
    /// Ensure only one LierSync desktop instance can run per user session.
    pub fn acquire() -> Option<Self> {
        Self::acquire_for_name("Local\\LierSync_SingleInstance_v1")
    }

    pub fn acquire_for_name(name: &str) -> Option<Self> {
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
            use windows_sys::Win32::System::Threading::CreateMutexW;

            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
            if handle.is_null() {
                return None;
            }
            if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
                unsafe { CloseHandle(handle) };
                return None;
            }
            Some(Self { handle })
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = name;
            std::net::TcpListener::bind(("127.0.0.1", 47791))
                .ok()
                .map(|_lock| Self { _lock })
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.handle) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_sendto_path_points_to_liersync_lnk() {
        let p = windows_sendto_lnk_path().expect("APPDATA present");
        assert!(p.ends_with("SendTo\\LierSync.lnk"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn single_instance_guard_blocks_second_acquire_until_dropped() {
        let name = format!("Local\\LierSync_Test_{}", std::process::id());
        let first = SingleInstanceGuard::acquire_for_name(&name);
        assert!(first.is_some());
        let second = SingleInstanceGuard::acquire_for_name(&name);
        assert!(second.is_none());
        drop(first);
        let third = SingleInstanceGuard::acquire_for_name(&name);
        assert!(third.is_some());
    }
}
