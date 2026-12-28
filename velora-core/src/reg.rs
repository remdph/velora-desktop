//! Minimal registry access.

use windows::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE, WIN32_ERROR};
pub use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER as HKCU, HKEY_LOCAL_MACHINE as HKLM};
use windows::Win32::System::Registry::{
    KEY_NOTIFY, KEY_READ, KEY_WRITE, REG_BINARY, REG_DWORD, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, REG_OPTION_VOLATILE, REG_ROUTINE_FLAGS, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW,
    RegDeleteKeyW, RegEnumKeyExW, RegEnumValueW, RegGetValueW, RegOpenKeyExW, RegNotifyChangeKeyValue, RegQueryInfoKeyW, RegSetKeyValueW,
};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::core::HSTRING;

fn read(root: HKEY, key: &str, name: &str, kind: REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
    let (key, name) = (HSTRING::from(key), HSTRING::from(name));
    unsafe {
        let mut size = 0u32;
        if RegGetValueW(root, &key, &name, kind, None, None, Some(&mut size)) != ERROR_SUCCESS {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if RegGetValueW(root, &key, &name, kind, None, Some(data.as_mut_ptr().cast()), Some(&mut size)) != ERROR_SUCCESS {
            return None;
        }
        data.truncate(size as usize);
        Some(data)
    }
}

pub fn dword(root: HKEY, key: &str, name: &str) -> Option<u32> {
    let data = read(root, key, name, RRF_RT_REG_DWORD)?;
    Some(u32::from_le_bytes(data.get(..4)?.try_into().ok()?))
}

pub fn binary(root: HKEY, key: &str, name: &str) -> Option<Vec<u8>> {
    read(root, key, name, RRF_RT_REG_BINARY)
}

pub fn string(root: HKEY, key: &str, name: &str) -> Option<String> {
    let data = read(root, key, name, RRF_RT_REG_SZ)?;
    let wide: Vec<u16> = data.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    Some(crate::win::from_wide(&wide))
}

/// Something that is about to change in a key, or in those inside it.
pub struct Change {
    key: HKEY,
    event: HANDLE,
}

impl Change {
    /// From now on. The thread that asks has to be the one that waits.
    pub fn of(root: HKEY, key: &str) -> Option<Self> {
        unsafe {
            let mut open = HKEY::default();
            if RegOpenKeyExW(root, &HSTRING::from(key), None, KEY_NOTIFY, &mut open) != ERROR_SUCCESS {
                return None;
            }
            let Ok(event) = CreateEventW(None, true, false, None) else {
                let _ = RegCloseKey(open);
                return None;
            };
            let change = Self { key: open, event };
            let what = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET;
            (RegNotifyChangeKeyValue(open, true, what, Some(event), true) == ERROR_SUCCESS).then_some(change)
        }
    }

    pub fn wait(self) {
        let _ = unsafe { WaitForSingleObject(self.event, INFINITE) };
    }
}

impl Drop for Change {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.key);
            let _ = CloseHandle(self.event);
        }
    }
}

/// Names of the keys inside another.
pub fn keys(root: HKEY, key: &str) -> Vec<String> {
    let mut found = Vec::new();
    unsafe {
        let mut open = HKEY::default();
        if RegOpenKeyExW(root, &HSTRING::from(key), None, KEY_READ, &mut open) != ERROR_SUCCESS {
            return found;
        }
        let mut name = [0u16; 256];
        loop {
            let mut length = name.len() as u32;
            let (name_at, index) = (windows::core::PWSTR(name.as_mut_ptr()), found.len() as u32);
            if RegEnumKeyExW(open, index, Some(name_at), &mut length, None, None, None, None) != ERROR_SUCCESS {
                break;
            }
            found.push(String::from_utf16_lossy(&name[..length as usize]));
        }
        let _ = RegCloseKey(open);
    }
    found
}

/// Names of the values of a key.
pub fn names(root: HKEY, key: &str) -> Vec<String> {
    let mut found = Vec::new();
    unsafe {
        let mut open = HKEY::default();
        if RegOpenKeyExW(root, &HSTRING::from(key), None, KEY_READ, &mut open) != ERROR_SUCCESS {
            return found;
        }
        // The longest there can be.
        let mut name = vec![0u16; 16384];
        for index in 0.. {
            let mut length = name.len() as u32;
            let name_at = windows::core::PWSTR(name.as_mut_ptr());
            if RegEnumValueW(open, index, Some(name_at), &mut length, None, None, None, None) != ERROR_SUCCESS {
                break;
            }
            // That of the key itself has none.
            if length > 0 {
                found.push(String::from_utf16_lossy(&name[..length as usize]));
            }
        }
        let _ = RegCloseKey(open);
    }
    found
}

fn check(result: WIN32_ERROR, what: &str) -> Result<(), String> {
    if result == ERROR_SUCCESS || result == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    Err(format!("{what}: {}", windows::core::Error::from_hresult(result.to_hresult()).message()))
}

pub fn exists(root: HKEY, key: &str) -> bool {
    let mut open = HKEY::default();
    let found = unsafe { RegOpenKeyExW(root, &HSTRING::from(key), None, KEY_READ, &mut open) } == ERROR_SUCCESS;
    if found {
        let _ = unsafe { RegCloseKey(open) };
    }
    found
}

/// Creates a key that Windows forgets when the session ends.
pub fn create_volatile(root: HKEY, key: &str) -> Result<(), String> {
    let mut open = HKEY::default();
    unsafe {
        check(RegCreateKeyExW(root, &HSTRING::from(key), None, None, REG_OPTION_VOLATILE, KEY_WRITE, None, &mut open, None), key)?;
        let _ = RegCloseKey(open);
    }
    Ok(())
}

/// Writes a text value, creating the key. An empty name is the default value.
pub fn set_string(root: HKEY, key: &str, name: &str, value: &str) -> Result<(), String> {
    let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let bytes = (wide.len() * 2) as u32;
    let (sub, name) = (HSTRING::from(key), HSTRING::from(name));
    check(unsafe { RegSetKeyValueW(root, &sub, &name, REG_SZ.0, Some(wide.as_ptr().cast()), bytes) }, key)
}

pub fn set_dword(root: HKEY, key: &str, name: &str, value: u32) -> Result<(), String> {
    let (sub, name) = (HSTRING::from(key), HSTRING::from(name));
    check(unsafe { RegSetKeyValueW(root, &sub, &name, REG_DWORD.0, Some((&raw const value).cast()), 4) }, key)
}

pub fn set_binary(root: HKEY, key: &str, name: &str, value: &[u8]) -> Result<(), String> {
    let (sub, name) = (HSTRING::from(key), HSTRING::from(name));
    check(unsafe { RegSetKeyValueW(root, &sub, &name, REG_BINARY.0, Some(value.as_ptr().cast()), value.len() as u32) }, key)
}

pub fn delete_value(root: HKEY, key: &str, name: &str) -> Result<(), String> {
    check(unsafe { RegDeleteKeyValueW(root, &HSTRING::from(key), &HSTRING::from(name)) }, key)
}

/// Deletes one key, which must not have subkeys.
pub fn delete_key(root: HKEY, key: &str) -> Result<(), String> {
    check(unsafe { RegDeleteKeyW(root, &HSTRING::from(key)) }, key)
}

/// Deletes a key only when it holds neither values nor subkeys.
pub fn delete_if_empty(root: HKEY, key: &str) {
    unsafe {
        let mut handle = HKEY::default();
        if RegOpenKeyExW(root, &HSTRING::from(key), None, KEY_READ, &mut handle) != ERROR_SUCCESS {
            return;
        }
        let (mut keys, mut values) = (1, 1);
        let known = RegQueryInfoKeyW(
            handle,
            None,
            None,
            None,
            Some(&mut keys),
            None,
            None,
            Some(&mut values),
            None,
            None,
            None,
            None,
        );
        let _ = RegCloseKey(handle);
        if known == ERROR_SUCCESS && keys == 0 && values == 0 {
            let _ = delete_key(root, key);
        }
    }
}
