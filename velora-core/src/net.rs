//! Bringing things from the Internet, the way Windows does it: with its proxy and its certificates.

use std::ops::Range;
use std::time::Duration;
use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

/// How many times in a row a download may break without bringing anything.
const TIMES: u32 = 4;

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
pub fn get(address: &str, most: usize, heard: impl FnMut(usize)) -> std::result::Result<Vec<u8>, Failure> {
    let mut data = Vec::new();
    ask(address, None, most, &mut data, heard).map(|()| data)
}

/// Brings only a stretch of what is there. When the connection breaks it goes on from where it was, a few times.
pub fn get_part(address: &str, part: Range<u64>, mut heard: impl FnMut(usize)) -> std::result::Result<Vec<u8>, Failure> {
    let size = (part.end - part.start) as usize;
    let wait = |times| std::thread::sleep(Duration::from_secs(1u64 << times));
    insist(size, wait, |data| {
        let before = data.len();
        ask(address, Some(part.start + before as u64..part.end), size - before, data, |n| heard(before + n))
    })
}

/// Takes a text to an address that begins with `https://`. What it answers does not matter, but whether it took it.
pub fn send(address: &str, kind: &str, text: &str) -> std::result::Result<(), Failure> {
    let (host, path) = parts(address)?;
    unsafe {
        let session = Connection::new(WinHttpOpen(w!("Velora"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 15_000, 15_000, 20_000)?;
        let server = Connection::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let request = Connection::new(WinHttpOpenRequest(server.0, w!("POST"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        // It goes where it was meant to, or nowhere.
        let nowhere_else = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_le_bytes();
        WinHttpSetOption(Some(request.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&nowhere_else))?;
        let about: Vec<u16> = format!("Content-Type: {kind}").encode_utf16().collect();
        let size = text.len() as u32;
        WinHttpSendRequest(request.0, Some(&about), Some(text.as_ptr().cast()), size, size, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        match status_of(&request)? {
            200..=299 => Ok(()),
            other => Err(Failure::Status(other)),
        }
    }
}

fn parts(address: &str) -> std::result::Result<(&str, &str), Failure> {
    let rest = address.strip_prefix("https://").ok_or(Failure::TooLong)?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    Ok((host, if path.is_empty() { "/" } else { path }))
}

unsafe fn status_of(request: &Connection) -> Result<u32> {
    let (mut status, mut size) = (0u32, 4u32);
    let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
    unsafe { WinHttpQueryHeaders(request.0, what, PCWSTR::null(), Some((&raw mut status).cast()), &mut size, std::ptr::null_mut())? };
    Ok(status)
}

/// Goes on with `more`, which adds to what there is, until there are `size` bytes.
fn insist(size: usize, wait: impl Fn(u32), mut more: impl FnMut(&mut Vec<u8>) -> std::result::Result<(), Failure>) -> std::result::Result<Vec<u8>, Failure> {
    let mut data: Vec<u8> = Vec::with_capacity(size);
    let mut broken = 0;
    while data.len() < size {
        let before = data.len();
        let failure = match more(&mut data) {
            Ok(()) if data.len() == size => break,
            // It ended too soon.
            Ok(()) => Failure::TooLong,
            // It is not there, or it is something else. Asking again would not change it.
            Err(e @ (Failure::Status(400..=499) | Failure::TooLong)) => return Err(e),
            Err(e) => e,
        };
        broken = if data.len() > before { 1 } else { broken + 1 };
        if broken > TIMES {
            return Err(failure);
        }
        crate::log!("the download broke after {} of {size} bytes: {failure:?}", data.len());
        wait(broken);
    }
    Ok(data)
}

/// Adds to `data` what is at an address, or a stretch of it.
fn ask(address: &str, part: Option<Range<u64>>, most: usize, data: &mut Vec<u8>, mut heard: impl FnMut(usize)) -> std::result::Result<(), Failure> {
    let (host, path) = parts(address)?;
    unsafe {
        // Nothing about the user or the computer: only what asks.
        let session = Connection::new(WinHttpOpen(w!("Velora"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 15_000, 15_000, 30_000)?;
        let server = Connection::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let path = HSTRING::from(path);
        let request = Connection::new(WinHttpOpenRequest(server.0, w!("GET"), &path, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        let stretch: Option<Vec<u16>> = part.as_ref().map(|p| format!("Range: bytes={}-{}", p.start, p.end - 1).encode_utf16().collect());
        WinHttpSendRequest(request.0, stretch.as_deref(), None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let status = status_of(&request)?;
        // Some that stand in between answer with the whole when they are asked for a stretch.
        let mut skip = match (&part, status) {
            (None, 200) | (Some(_), 206) => 0,
            (Some(part), 200) => part.start,
            _ => return Err(Failure::Status(status)),
        };
        let (mut got, mut buffer) = (0, vec![0u8; 64 * 1024]);
        loop {
            let mut read = 0;
            WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut read)?;
            if read == 0 {
                return Ok(());
            }
            let jump = skip.min(read as u64);
            skip -= jump;
            let mut new = &buffer[jump as usize..read as usize];
            if part.is_some() && got + new.len() > most {
                new = &new[..most - got];
            }
            data.extend_from_slice(new);
            got += new.len();
            heard(got);
            if got > most {
                return Err(Failure::TooLong);
            }
            if part.is_some() && got == most {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn broken() -> Failure {
        Failure::Windows(windows::core::Error::empty())
    }

    #[test]
    fn a_download_that_breaks_goes_on_from_where_it_was() {
        let whole: Vec<u8> = (0..100).collect();
        let mut asked = Vec::new();
        let data = insist(100, |_| {}, |data| {
            asked.push(data.len());
            let next = (data.len() + 30).min(100);
            data.extend_from_slice(&whole[data.len()..next]);
            if next < 100 { Err(broken()) } else { Ok(()) }
        });
        assert_eq!((data.unwrap(), asked), (whole, vec![0, 30, 60, 90]));
    }

    #[test]
    fn it_gives_up_when_nothing_comes_or_it_is_not_there() {
        let mut times = 0;
        assert!(insist(9, |_| {}, |_| { times += 1; Err(broken()) }).is_err());
        assert_eq!(times, TIMES + 1);
        times = 0;
        assert!(matches!(insist(9, |_| {}, |_| { times += 1; Err(Failure::Status(404)) }), Err(Failure::Status(404))));
        assert_eq!(times, 1);
        // One that always ends too soon does not go on for ever.
        assert!(insist(9, |_| {}, |_| Ok(())).is_err());
    }

    /// Goes to the Internet.
    #[test]
    #[ignore]
    fn an_installer_comes_whole_in_stretches() {
        let address = "https://github.com/remdph/velora-desktop/releases/download/v0.4.0/Velora-0.4.0-setup.exe";
        let mut data = get_part(address, 0..5_000_000, |_| {}).unwrap();
        data.extend(get_part(address, 5_000_000..17_126_400, |_| {}).unwrap());
        assert_eq!(crate::pack::hash(&data), "9a10b229137bdc8d28a7581296dc20285e89ff95953e12b604e99e45661bd869");
    }

    /// Goes to the Internet.
    #[test]
    #[ignore]
    fn a_stretch_is_the_same_as_in_the_whole() {
        let address = "https://github.com/remdph/velora-desktop/releases/download/v0.4.0/Velora-0.4.0-setup.exe.sha256";
        let whole = get(address, 1 << 20, |_| {}).unwrap();
        assert_eq!(get_part(address, 10..50, |_| {}).unwrap(), whole[10..50]);
        assert_eq!(get_part(address, 0..whole.len() as u64, |_| {}).unwrap(), whole);
        assert!(matches!(get_part("https://github.com/remdph/velora-desktop/releases/download/v0.4.0/nothing", 0..9, |_| {}), Err(Failure::Status(404))));
    }
}
