//! A console without a window (ConPTY), and the program that runs in it.

use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Console::*;
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::Threading::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, Result};

/// What there is once it has started.
struct Running {
    console: HPCON,
    /// Everything started from the shell closes with it.
    _job: OwnedHandle,
    pid: u32,
}

struct Inner {
    size: (usize, usize),
    running: Option<Running>,
    /// Nobody wants it any more.
    closed: bool,
}

/// Starting takes up to a second the first time, so it happens in a thread. What is written meanwhile waits.
pub struct Pty {
    inner: Arc<Mutex<Inner>>,
    input: Sender<Vec<u8>>,
}

fn size(columns: usize, lines: usize) -> COORD {
    COORD { X: columns.clamp(2, 2000) as i16, Y: lines.clamp(1, 1000) as i16 }
}

fn own(handle: HANDLE) -> OwnedHandle {
    unsafe { OwnedHandle::from_raw_handle(handle.0) }
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    use std::os::windows::io::AsRawHandle;
    HANDLE(handle.as_raw_handle())
}

impl Pty {
    /// Starts a command line. `output` gets what the program writes, and `end` is called once it closes. If it cannot
    /// start, `failed` gets the reason.
    pub fn start(
        command: &str,
        folder: Option<&str>,
        variables: &[(&'static str, String)],
        size: (usize, usize),
        output: impl FnMut(&[u8]) + Send + 'static,
        end: impl FnOnce() + Send + 'static,
        failed: impl FnOnce(windows::core::Error) + Send + 'static,
    ) -> Self {
        let inner = Arc::new(Mutex::new(Inner { size, running: None, closed: false }));
        let (input, pending) = channel::<Vec<u8>>();
        let (command, folder, variables, place) = (command.to_owned(), folder.map(str::to_owned), variables.to_vec(), inner.clone());
        std::thread::spawn(move || {
            if let Err(e) = Self::open(&command, folder.as_deref(), &variables, &place, pending, output, end) {
                failed(e);
            }
        });
        Self { inner, input }
    }

    fn open(
        command: &str,
        folder: Option<&str>,
        variables: &[(&'static str, String)],
        place: &Mutex<Inner>,
        pending: Receiver<Vec<u8>>,
        mut output: impl FnMut(&[u8]) + Send + 'static,
        end: impl FnOnce() + Send + 'static,
    ) -> Result<()> {
        let (columns, lines) = place.lock().unwrap().size;
        unsafe {
            // Whoever opened the terminal may have been told to ignore Ctrl+C, and that would go on to the shell.
            let _ = SetConsoleCtrlHandler(None, false);
            let (mut in_read, mut in_write, mut out_read, mut out_write) = Default::default();
            CreatePipe(&mut in_read, &mut in_write, None, 0)?;
            CreatePipe(&mut out_read, &mut out_write, None, 1 << 16)?;
            let (in_read, in_write, out_read, out_write) = (own(in_read), own(in_write), own(out_read), own(out_write));
            let console = CreatePseudoConsole(size(columns, lines), raw(&in_read), raw(&out_write), 0)?;

            let mut needed = 0;
            let _ = InitializeProcThreadAttributeList(None, 1, None, &mut needed);
            let mut memory = vec![0usize; needed.div_ceil(size_of::<usize>())];
            let list = LPPROC_THREAD_ATTRIBUTE_LIST(memory.as_mut_ptr().cast());
            InitializeProcThreadAttributeList(Some(list), 1, None, &mut needed)?;
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                Some(console.0 as *const _),
                size_of::<HPCON>(),
                None,
                None,
            )?;
            let mut startup = STARTUPINFOEXW { lpAttributeList: list, ..Default::default() };
            startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            // Without this, a program started from a console would inherit the handles of ours.
            startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;

            // The rest of the variables are those of this process.
            let mut all: Vec<(String, String)> =
                std::env::vars().filter(|(name, _)| !variables.iter().any(|(v, _)| v.eq_ignore_ascii_case(name))).collect();
            all.extend(variables.iter().map(|(n, v)| (n.to_string(), v.clone())));
            all.sort_by_key(|(name, _)| name.to_uppercase());
            let block: Vec<u16> =
                all.iter().flat_map(|(n, v)| format!("{n}={v}\0").encode_utf16().collect::<Vec<_>>()).chain([0]).collect();

            let mut line: Vec<u16> = command.encode_utf16().chain([0]).collect();
            let folder = folder.map(HSTRING::from);
            let at = folder.as_ref().map_or(PCWSTR::null(), |f| PCWSTR(f.as_ptr()));
            let mut info = PROCESS_INFORMATION::default();
            let flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED;
            let started = CreateProcessW(
                None,
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                flags,
                Some(block.as_ptr().cast()),
                at,
                &startup.StartupInfo,
                &mut info,
            );
            DeleteProcThreadAttributeList(list);
            if let Err(e) = started {
                ClosePseudoConsole(console);
                return Err(e);
            }
            let (process, thread) = (own(info.hProcess), own(info.hThread));
            let job = own(CreateJobObjectW(None, None)?);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            // Programs that ask to outlive the console, such as an editor opened from it, may do so.
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
            let size = size_of_val(&limits) as u32;
            SetInformationJobObject(raw(&job), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size)?;
            AssignProcessToJobObject(raw(&job), raw(&process))?;
            ResumeThread(raw(&thread));
            // The console has its own copies. Keeping these would hide the end of the program.
            drop((in_read, out_write));

            let mut reader = File::from(out_read);
            std::thread::spawn(move || {
                let mut buffer = vec![0u8; 1 << 16];
                while let Ok(count @ 1..) = reader.read(&mut buffer) {
                    output(&buffer[..count]);
                }
            });
            // The console stays open after its program, so its output does not say when that is.
            std::thread::spawn(move || {
                WaitForSingleObject(raw(&process), INFINITE);
                // Time for the last words to arrive.
                std::thread::sleep(std::time::Duration::from_millis(60));
                end();
            });
            // A program that does not read its input would block whoever writes to it.
            let mut writer = File::from(in_write);
            std::thread::spawn(move || {
                while let Ok(data) = pending.recv() {
                    if writer.write_all(&data).is_err() {
                        return;
                    }
                }
            });
            let mut inner = place.lock().unwrap();
            if inner.closed {
                close(console);
            } else {
                if inner.size != (columns, lines) {
                    let _ = ResizePseudoConsole(console, self::size(inner.size.0, inner.size.1));
                }
                inner.running = Some(Running { console, _job: job, pid: info.dwProcessId });
            }
            Ok(())
        }
    }

    pub fn write(&self, data: impl Into<Vec<u8>>) {
        let _ = self.input.send(data.into());
    }

    pub fn resize(&self, columns: usize, lines: usize) {
        let mut inner = self.inner.lock().unwrap();
        inner.size = (columns, lines);
        if let Some(running) = &inner.running {
            let _ = unsafe { ResizePseudoConsole(running.console, size(columns, lines)) };
        }
    }

    /// Whether the shell has anything running inside it.
    pub fn is_busy(&self) -> bool {
        let Some(pid) = self.inner.lock().unwrap().running.as_ref().map(|r| r.pid) else { return false };
        velora_core::process::children(pid).iter().any(|name| !name.eq_ignore_ascii_case("conhost.exe"))
    }
}

/// It waits for whoever reads the output, which goes on in its own thread.
fn close(console: HPCON) {
    std::thread::spawn(move || unsafe { ClosePseudoConsole(console) });
}

impl Drop for Pty {
    fn drop(&mut self) {
        let mut inner = self.inner.lock().unwrap();
        inner.closed = true;
        if let Some(running) = inner.running.take() {
            close(running.console);
        }
    }
}
