//! Keeps an eye on the programs of Velora: whether one ends because of an error, or stops answering. What to do about it
//! is in [`velora_core::reports`].

use std::cell::{Cell, RefCell};
use velora_core::win::{Handle, process_path, window_pid};
use velora_core::{log, reports};
use windows::Win32::Foundation::{HWND, LPARAM, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible};
use windows::core::BOOL;

struct Program {
    process: Handle,
    pid: u32,
    name: String,
    /// How many times in a row it did not answer.
    stuck: u32,
}

#[derive(Default)]
pub struct Watch {
    programs: RefCell<Vec<Program>>,
    turn: Cell<u32>,
}

/// Turns, of a second each, between one look at the windows and the next.
const EVERY: u32 = 5;
/// Looks without an answer until it counts. Windows already waits for five seconds before the first.
const PATIENCE: u32 = 2;

impl Watch {
    /// Those that were already here, because this desktop takes the place of another.
    pub fn begin(&self) {
        unsafe extern "system" fn collect(hwnd: HWND, found: LPARAM) -> BOOL {
            unsafe {
                let found = &mut *(found.0 as *mut Vec<u32>);
                let pid = window_pid(hwnd);
                if !found.contains(&pid) {
                    found.push(pid);
                }
            }
            true.into()
        }
        let mut found = Vec::<u32>::new();
        let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut found as isize)) };
        found.into_iter().for_each(|pid| self.add(pid));
    }

    /// A program of Velora has started.
    pub fn add(&self, pid: u32) {
        let Some(name) = process_path(pid).and_then(|p| Some(p.file_stem()?.to_string_lossy().to_lowercase())) else { return };
        let ours = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_owned())) == process_path(pid).and_then(|p| p.parent().map(|p| p.to_owned()));
        if !ours || pid == std::process::id() || self.programs.borrow().iter().any(|p| p.pid == pid) {
            return;
        }
        match unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
            Ok(process) => self.programs.borrow_mut().push(Program { process: Handle(process), pid, name, stuck: 0 }),
            Err(e) => log!("watch {name}: {e}"),
        }
    }

    /// Once a second.
    pub fn look(&self) {
        let mut ended = Vec::new();
        self.programs.borrow_mut().retain(|p| {
            let mut code = 0;
            let gone = unsafe { WaitForSingleObject(p.process.0, 0) } == WAIT_OBJECT_0;
            if gone && unsafe { GetExitCodeProcess(p.process.0, &mut code) }.is_ok() && reports::is_failure(code) {
                ended.push((p.name.clone(), p.pid, code));
            }
            !gone
        });
        ended.into_iter().for_each(|(name, pid, code)| reports::ended(&name, pid, code));
        self.turn.set((self.turn.get() + 1) % EVERY);
        if self.turn.get() == 0 && !self.programs.borrow().is_empty() {
            self.look_at_windows();
        }
    }

    fn look_at_windows(&self) {
        unsafe extern "system" fn collect(hwnd: HWND, found: LPARAM) -> BOOL {
            unsafe {
                // Whose window it is costs nothing, and rules out nearly all of them.
                let found = &mut *(found.0 as *mut (Vec<u32>, Vec<u32>));
                let pid = window_pid(hwnd);
                if found.0.contains(&pid) && IsWindowVisible(hwnd).as_bool() && reports::is_stuck(hwnd) {
                    found.1.push(pid);
                }
            }
            true.into()
        }
        let mut found = (self.programs.borrow().iter().map(|p| p.pid).collect::<Vec<_>>(), Vec::<u32>::new());
        let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut found as isize)) };
        for program in self.programs.borrow_mut().iter_mut() {
            program.stuck = if found.1.contains(&program.pid) { program.stuck + 1 } else { 0 };
            // Once for each time that it stops.
            if program.stuck == PATIENCE {
                log!("{} does not answer", program.name);
                reports::hang(program.pid);
            }
        }
    }
}
