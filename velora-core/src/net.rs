//! Bringing things from the Internet, the way Windows does it: with its proxy and its certificates.

use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

#[derive(Debug)]
pub enum Failure {
    Windows(windows::core::Error),
    Status(u32),
    TooLong,
}

impl From<windows::core::Error> for Failure {
    fn from(e: windows::core::Error) -> Self {
        Self::Windows(e)
    }
}

struct Connection(*mut core::ffi::c_void);

impl Connection {
    fn new(raw: *mut core::ffi::c_void) -> Result<Self> {
        if raw.is_null() { Err(windows::core::Error::from_thread()) } else { Ok(Self(raw)) }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Brings what is at an address that begins with `https://`, up to `most` bytes. `heard` gets how many there are.
pub fn get(address: &str, most: usize, mut heard: impl FnMut(usize)) -> std::result::Result<Vec<u8>, Failure> {
    let rest = address.strip_prefix("https://").ok_or(Failure::TooLong)?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    unsafe {
        // Nothing about the user or the computer: only what asks.
        let session = Connection::new(WinHttpOpen(w!("Velora"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 15_000, 15_000, 30_000)?;
        let server = Connection::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let path = HSTRING::from(if path.is_empty() { "/" } else { path });
        let request = Connection::new(WinHttpOpenRequest(server.0, w!("GET"), &path, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let (mut status, mut size) = (0u32, 4u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        WinHttpQueryHeaders(request.0, what, PCWSTR::null(), Some((&raw mut status).cast()), &mut size, std::ptr::null_mut())?;
        if status != 200 {
            return Err(Failure::Status(status));
        }
        let (mut data, mut part) = (Vec::new(), vec![0u8; 64 * 1024]);
        loop {
            let mut read = 0;
            WinHttpReadData(request.0, part.as_mut_ptr().cast(), part.len() as u32, &mut read)?;
            if read == 0 {
                return Ok(data);
            }
            data.extend_from_slice(&part[..read as usize]);
            heard(data.len());
            if data.len() > most {
                return Err(Failure::TooLong);
            }
        }
    }
}
