//! The small settings Windows keeps for each user, changed at once in every program.

use windows::Win32::UI::WindowsAndMessaging::{
    SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SYSTEM_PARAMETERS_INFO_ACTION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

pub type What = SYSTEM_PARAMETERS_INFO_ACTION;

/// Reads something of the size of `T`. `number` is for what asks for its size.
pub fn get<T: Default>(what: What, number: u32) -> T {
    let mut value = T::default();
    let _ = unsafe { SystemParametersInfoW(what, number, Some((&raw mut value).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    value
}

pub fn read<T>(what: What, value: &mut T) -> bool {
    unsafe { SystemParametersInfoW(what, size_of::<T>() as u32, Some((value as *mut T).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok()
}

fn said(result: windows::core::Result<()>) -> Result<(), String> {
    result.map_err(|e| e.message())
}

/// For what goes in the number itself.
pub fn set(what: What, number: u32) -> Result<(), String> {
    said(unsafe { SystemParametersInfoW(what, number, None, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) })
}

/// For what goes in the place of the address.
pub fn set_wide(what: What, value: u32) -> Result<(), String> {
    said(unsafe { SystemParametersInfoW(what, 0, Some(value as usize as *mut _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) })
}

pub fn write<T>(what: What, value: &T) -> Result<(), String> {
    said(unsafe { SystemParametersInfoW(what, size_of::<T>() as u32, Some((value as *const T).cast_mut().cast()), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) })
}
