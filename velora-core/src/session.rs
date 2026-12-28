//! Ending the session of the user.

use crate::win::Handle;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Shutdown::{EXIT_WINDOWS_FLAGS, ExitWindowsEx, SHTDN_REASON_FLAG_PLANNED};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{PCWSTR, Result};

/// Lets this program use a right its user already has, such as `SE_SHUTDOWN_NAME`.
pub fn allow(right: PCWSTR) -> Result<()> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token)?;
        let token = Handle(token);
        let mut privileges = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
        LookupPrivilegeValueW(None, right, &mut privileges.Privileges[0].Luid)?;
        privileges.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        AdjustTokenPrivileges(token.0, false, Some(&privileges), 0, None, None)
    }
}

/// Restarts, shuts down or signs out, letting programs save their work.
pub fn end(flags: EXIT_WINDOWS_FLAGS) -> Result<()> {
    allow(windows::Win32::Security::SE_SHUTDOWN_NAME)?;
    unsafe { ExitWindowsEx(flags, SHTDN_REASON_FLAG_PLANNED) }
}
