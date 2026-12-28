//! A running agent: a process without a window that is written to and read line by line.

use crate::dialect::Delivery;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use velora_core::win::Handle;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// Lines with the number of the process that wrote each. `None` when it ended.
type Lines = VecDeque<(u64, Option<String>)>;

/// What every process says, in the order it arrives.
#[derive(Clone)]
pub struct Inbox {
    lines: Arc<Mutex<Lines>>,
    target: isize,
    message: u32,
}

impl Inbox {
    /// Posts `message` to `target` when something arrives.
    pub fn new(target: HWND, message: u32) -> Self {
        Self { lines: Arc::default(), target: target.0 as isize, message }
    }

    fn put(&self, number: u64, line: Option<String>) {
        let mut lines = self.lines.lock().unwrap();
        lines.push_back((number, line));
        // One message is enough for everything that arrives before it is served.
        if lines.len() == 1 {
            let _ = unsafe { PostMessageW(Some(HWND(self.target as *mut _)), self.message, WPARAM(0), LPARAM(0)) };
        }
    }

    pub fn take(&self) -> Lines {
        std::mem::take(&mut *self.lines.lock().unwrap())
    }
}

pub struct Run {
    pub number: u64,
    child: Child,
    input: Option<ChildStdin>,
    /// Holds the process and everything it starts, and ends them all when it is dropped.
    _job: Handle,
    complaints: Arc<Mutex<String>>,
}

/// A group of processes that lives no longer than its handle.
fn job(process: HANDLE) -> windows::core::Result<Handle> {
    unsafe {
        let job = Handle(CreateJobObjectW(None, None)?);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = size_of_val(&limits) as u32;
        SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size)?;
        AssignProcessToJobObject(job.0, process)?;
        Ok(job)
    }
}

impl Run {
    pub fn start(mut command: Command, folder: &str, delivery: Delivery, number: u64, inbox: &Inbox) -> std::io::Result<Self> {
        command.current_dir(folder).creation_flags(CREATE_NO_WINDOW.0);
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let job = job(HANDLE(child.as_raw_handle())).map_err(std::io::Error::other)?;
        let (output, errors) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let sender = inbox.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(output);
            let mut line = Vec::new();
            while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                sender.put(number, Some(String::from_utf8_lossy(&line).trim_end().to_owned()));
                line.clear();
            }
            sender.put(number, None);
        });
        let complaints = Arc::new(Mutex::new(String::new()));
        let shared = complaints.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(errors);
            let mut chunk = [0u8; 2048];
            while let Ok(n @ 1..) = reader.read(&mut chunk) {
                let mut all = shared.lock().unwrap();
                all.push_str(&String::from_utf8_lossy(&chunk[..n]));
                // Only the end says what went wrong.
                let extra = all.chars().count().saturating_sub(4000);
                *all = all.chars().skip(extra).collect();
            }
        });
        let input = child.stdin.take();
        let mut run = Self { number, child, input, _job: job, complaints };
        match delivery {
            Delivery::Open(line) => run.write(&line),
            Delivery::Whole(text) => {
                run.write(&text);
                run.input = None;
            }
            Delivery::Sent => run.input = None,
        }
        Ok(run)
    }

    /// Writes a line. A process that is gone says so by ending, not here.
    pub fn write(&mut self, line: &str) {
        if let Some(input) = &mut self.input
            && !line.is_empty()
        {
            let _ = input.write_all(line.as_bytes()).and_then(|()| input.write_all(b"\n")).and_then(|()| input.flush());
        }
    }

    /// The last thing it complained about.
    pub fn complaint(&self) -> String {
        let all = self.complaints.lock().unwrap();
        all.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().chars().take(400).collect()
    }

    /// Lets it finish by itself, which saves the conversation, instead of ending it at once.
    pub fn release(mut self) {
        self.input = None;
        std::thread::spawn(move || {
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(6) && matches!(self.child.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(50));
            }
        });
    }
}
