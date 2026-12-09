//! Minimal Windows registry access over windows-sys (the per-user startup entry, the CPU name).

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegGetValueW, RegSetValueExW, KEY_SET_VALUE,
    REG_BINARY, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
};
pub use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Raw value bytes, or None when the key or value does not exist.
fn read(root: HKEY, subkey: &str, name: &str, flags: u32) -> Result<Option<Vec<u8>>, String> {
    let (key, value) = (wide(subkey), wide(name));
    let mut len: u32 = 0;
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let data = if buf.is_empty() { null_mut() } else { buf.as_mut_ptr().cast() };
        // SAFETY: strings are NUL-terminated; `data` is null (size query) or `len` writable bytes.
        let rc = unsafe { RegGetValueW(root, key.as_ptr(), value.as_ptr(), flags, null_mut(), data, &mut len) };
        match rc {
            ERROR_SUCCESS if !buf.is_empty() || len == 0 => {
                buf.truncate(len as usize);
                return Ok(Some(buf));
            }
            // First pass only reported the size, or the value grew in between: retry with room.
            ERROR_SUCCESS | ERROR_MORE_DATA => buf = vec![0u8; len.max(1) as usize],
            ERROR_FILE_NOT_FOUND => return Ok(None),
            e => return Err(format!("registry read failed (error {e})")),
        }
    }
}

pub fn read_string(root: HKEY, subkey: &str, name: &str) -> Result<Option<String>, String> {
    Ok(read(root, subkey, name, RRF_RT_REG_SZ)?.map(|bytes| {
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units).trim_end_matches('\0').to_string()
    }))
}

pub fn read_binary(root: HKEY, subkey: &str, name: &str) -> Result<Option<Vec<u8>>, String> {
    read(root, subkey, name, RRF_RT_REG_BINARY)
}

fn write(root: HKEY, subkey: &str, name: &str, kind: u32, data: &[u8]) -> Result<(), String> {
    let (key, value) = (wide(subkey), wide(name));
    let mut hkey: HKEY = null_mut();
    // SAFETY: NUL-terminated strings; `hkey` is closed below on every path after a successful open.
    unsafe {
        let rc = RegCreateKeyExW(
            root,
            key.as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null(),
            &mut hkey,
            null_mut(),
        );
        if rc != ERROR_SUCCESS {
            return Err(format!("registry open failed (error {rc})"));
        }
        let rc = RegSetValueExW(hkey, value.as_ptr(), 0, kind, data.as_ptr(), data.len() as u32);
        RegCloseKey(hkey);
        if rc != ERROR_SUCCESS {
            return Err(format!("registry write failed (error {rc})"));
        }
    }
    Ok(())
}

pub fn write_string(root: HKEY, subkey: &str, name: &str, data: &str) -> Result<(), String> {
    let bytes: Vec<u8> = wide(data).iter().flat_map(|u| u.to_le_bytes()).collect();
    write(root, subkey, name, REG_SZ, &bytes)
}

pub fn write_binary(root: HKEY, subkey: &str, name: &str, data: &[u8]) -> Result<(), String> {
    write(root, subkey, name, REG_BINARY, data)
}

/// Remove a value; a missing key or value is already the wanted state.
pub fn delete_value(root: HKEY, subkey: &str, name: &str) -> Result<(), String> {
    let (key, value) = (wide(subkey), wide(name));
    // SAFETY: NUL-terminated strings.
    match unsafe { RegDeleteKeyValueW(root, key.as_ptr(), value.as_ptr()) } {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        e => Err(format!("registry delete failed (error {e})")),
    }
}
