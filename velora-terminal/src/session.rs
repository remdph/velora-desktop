//! One shell and what it has written.

use crate::marks::{Mark, Marks};
use crate::pty::Pty;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::{Flags, Hyperlink};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle, Processor};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use velora_core::config::TerminalOptions;
use windows::core::Result;

/// Links that never show: they say where each prompt begins and where the user writes. As part of the cells,
/// they follow the text wherever it goes when the window changes size.
const PROMPT: &str = "velora:prompt";
const INPUT: &str = "velora:input";

struct Shared {
    events: Mutex<Vec<Event>>,
    /// Tells the window that there is something new, once until it looks.
    wake: Box<dyn Fn() + Send + Sync>,
    asked: AtomicBool,
}

impl Shared {
    fn tell(&self) {
        if !self.asked.swap(true, Relaxed) {
            (self.wake)();
        }
    }
}

#[derive(Clone)]
pub struct Proxy(Arc<Shared>);

impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        self.0.events.lock().unwrap().push(event);
    }
}

#[derive(Clone, Copy)]
pub struct Size {
    pub columns: usize,
    pub lines: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.columns
    }
}

/// How a command went.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Command {
    pub text: String,
    pub started: Option<Instant>,
    pub took: Option<Duration>,
    /// Unknown until it ends.
    pub ok: Option<bool>,
}

pub struct State {
    pub term: Term<Proxy>,
    parser: Processor,
    marks: Marks,
    /// Where the current prompt began: lines from the oldest one kept, and column.
    prompt: Option<(i32, usize)>,
    /// The current one as it is read. The console draws everything again when its size changes, without the tags.
    prompt_text: String,
    /// The first one belongs to the first prompt, whose identifier is 0.
    pub commands: Vec<Command>,
    pub folder: Option<String>,
    pub running: bool,
    /// The program closed.
    pub ended: bool,
    /// Commands that ended since the window last looked.
    pub finished: Vec<Command>,
}

fn settings(options: &TerminalOptions) -> Config {
    let shape = match options.cursor.as_str() {
        "block" => CursorShape::Block,
        "underline" => CursorShape::Underline,
        _ => CursorShape::Beam,
    };
    Config {
        scrolling_history: options.scrollback as usize,
        default_cursor_style: CursorStyle { shape, blinking: options.cursor_blink },
        ..Config::default()
    }
}

impl State {
    fn new(options: &TerminalOptions, size: Size, proxy: Proxy) -> Self {
        let config = settings(options);
        Self {
            term: Term::new(config, &size, proxy),
            parser: Processor::new(),
            marks: Marks::default(),
            prompt: None,
            prompt_text: String::new(),
            commands: Vec::new(),
            folder: None,
            running: false,
            ended: false,
            finished: Vec::new(),
        }
    }

    fn feed(&mut self, data: &[u8]) {
        let mut marks = std::mem::take(&mut self.marks);
        marks.feed(data, self, |s, text| s.parser.advance(&mut s.term, text), |s, mark| s.mark(mark));
        self.marks = marks;
    }

    /// Programs can hold an update back until it is whole, but not forever.
    pub fn end_stuck_update(&mut self) {
        if self.parser.sync_timeout().sync_timeout().is_some_and(|t| t < Instant::now()) {
            self.parser.stop_sync(&mut self.term);
        }
    }

    fn tag(&mut self, at: Point, what: &str) {
        let id = self.commands.len().saturating_sub(1);
        self.term.grid_mut()[at.line][at.column].set_hyperlink(Some(Hyperlink::new(Some(id), what.to_owned())));
    }

    fn mark(&mut self, mark: Mark) {
        let cursor = self.term.grid().cursor.point;
        let history = self.term.history_size() as i32;
        match mark {
            Mark::Prompt => self.prompt = Some((history + cursor.line.0, cursor.column.0)),
            Mark::Input => {
                let Some((line, column)) = self.prompt.take() else { return };
                self.running = false;
                self.commands.push(Command::default());
                let line = Line(line - history).max(self.term.topmost_line());
                self.tag(Point::new(line, Column(column)), PROMPT);
                self.prompt_text.clear();
                if cursor.column.0 > 0 {
                    self.tag(Point::new(cursor.line, cursor.column - 1), INPUT);
                    if line == cursor.line && column == 0 {
                        self.prompt_text = self.beginning(line, cursor.column.0);
                    }
                }
            }
            Mark::Run => {
                let text = self.written();
                self.running = true;
                if let Some(command) = self.commands.last_mut() {
                    *command = Command { text, started: Some(Instant::now()), ..Default::default() };
                }
            }
            Mark::Done(code) => {
                self.running = false;
                if let Some(command) = self.commands.last_mut().filter(|c| c.ok.is_none())
                    && let Some(started) = command.started
                {
                    command.took = Some(started.elapsed());
                    command.ok = code.map(|c| c == 0);
                    self.finished.push(command.clone());
                }
            }
            Mark::Folder(folder) => self.folder = Some(folder),
        }
    }

    fn is_at(&self, point: Point, what: &str) -> Option<usize> {
        let link = self.term.grid()[point.line][point.column].hyperlink()?;
        (link.uri() == what).then(|| link.id().parse().ok()).flatten()
    }

    /// The command whose prompt begins in a line.
    pub fn prompt_in(&self, line: Line) -> Option<usize> {
        self.is_at(Point::new(line, Column(0)), PROMPT)
    }

    fn beginning(&self, line: Line, columns: usize) -> String {
        let row = &self.term.grid()[line];
        (0..columns.min(self.term.columns())).map(|c| row[Column(c)].c).collect()
    }

    /// Where the user began to write the current command: right after the prompt.
    fn input(&self) -> Option<Point> {
        let columns = self.prompt_text.chars().count();
        let cursor = self.term.grid().cursor.point;
        let near = (cursor.line.0 - 6).max(self.term.topmost_line().0)..=cursor.line.0;
        let same = |l: &i32| columns > 0 && columns < self.term.columns() && self.beginning(Line(*l), columns) == self.prompt_text;
        let read = near.rev().find(same).map(|l| Point::new(Line(l), Column(columns)));
        // The closest one: an old copy may be left above.
        self.tagged_input().max(read)
    }

    fn tagged_input(&self) -> Option<Point> {
        const FARTHEST: i32 = 60;
        let mut at = self.term.grid().cursor.point;
        let first = (at.line - FARTHEST).max(self.term.topmost_line());
        loop {
            if at.column.0 == 0 {
                at.line -= 1;
                if at.line < first {
                    return None;
                }
                at.column = self.term.last_column();
            } else {
                at.column -= 1;
            }
            if self.is_at(at, INPUT).is_some() {
                return Some(at.add(&self.term, alacritty_terminal::index::Boundary::None, 1));
            }
        }
    }

    /// The command as it was accepted. The cursor is already below it.
    fn written(&self) -> String {
        let end = self.term.grid().cursor.point;
        match self.input() {
            Some(start) if start < end => self.term.bounds_to_string(start, end).trim().to_owned(),
            _ => String::new(),
        }
    }

    /// What the user has written so far, when the cursor is at its end.
    pub fn typed(&self) -> Option<String> {
        if self.running || self.term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        let (start, cursor) = (self.input()?, self.term.grid().cursor.point);
        if start >= cursor {
            return None;
        }
        let row = &self.term.grid()[cursor.line];
        if (cursor.column.0..self.term.columns()).any(|c| row[Column(c)].c != ' ') {
            return None;
        }
        let mut text = String::new();
        let mut at = start;
        while at < cursor {
            let cell = &self.term.grid()[at.line][at.column];
            if !cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                text.push(cell.c);
            }
            at = at.add(&self.term, alacritty_terminal::index::Boundary::None, 1);
        }
        Some(text)
    }

    /// The closest prompt above or below a line.
    pub fn next_prompt(&self, from: Line, down: bool) -> Option<Line> {
        let (top, bottom) = (self.term.topmost_line().0, self.term.bottommost_line().0);
        let mut lines: Box<dyn Iterator<Item = i32>> =
            if down { Box::new(from.0 + 1..=bottom) } else { Box::new((top..from.0).rev()) };
        lines.find(|l| self.prompt_in(Line(*l)).is_some()).map(Line)
    }

    /// What the last command wrote.
    pub fn last_output(&self) -> Option<String> {
        let last = self.next_prompt(self.term.grid().cursor.point.line + 1, false)?;
        // While something runs, its own output. Otherwise, the prompt waiting is not it.
        let (start, end) = if self.running {
            (last, self.term.grid().cursor.point.line + 1)
        } else {
            (self.next_prompt(last, false)?, last)
        };
        if start + 1 >= end {
            return None;
        }
        let text = self.term.bounds_to_string(Point::new(start + 1, Column(0)), Point::new(end - 1, self.term.last_column()));
        Some(text.trim_end().to_owned()).filter(|t| !t.is_empty())
    }
}

pub struct Session {
    state: Arc<FairMutex<State>>,
    shared: Arc<Shared>,
    pub pty: Pty,
}

impl Session {
    pub fn start(
        command: &str,
        folder: Option<&str>,
        variables: &[(&str, String)],
        options: &TerminalOptions,
        size: Size,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        let shared = Arc::new(Shared { events: Mutex::default(), wake: Box::new(wake), asked: AtomicBool::new(false) });
        let state = Arc::new(FairMutex::new(State::new(options, size, Proxy(shared.clone()))));
        let (writes, tells) = (state.clone(), shared.clone());
        let read = move |data: &[u8]| {
            writes.lock().feed(data);
            tells.tell();
        };
        let (ends, tells) = (state.clone(), shared.clone());
        let end = move || {
            ends.lock().ended = true;
            tells.asked.store(false, Relaxed);
            tells.tell();
        };
        let pty = Pty::start(command, folder, variables, (size.columns, size.lines), read, end)?;
        Ok(Self { state, shared, pty })
    }

    pub fn state(&self) -> impl std::ops::DerefMut<Target = State> + '_ {
        self.state.lock()
    }

    /// What the terminal asks the window to do since the last time.
    pub fn events(&self) -> Vec<Event> {
        self.shared.asked.store(false, Relaxed);
        let mut events: MutexGuard<Vec<Event>> = self.shared.events.lock().unwrap();
        std::mem::take(&mut *events)
    }

    pub fn set_options(&self, options: &TerminalOptions) {
        self.state.lock().term.set_options(settings(options));
    }

    pub fn resize(&self, size: Size) {
        {
            let mut state = self.state.lock();
            if (state.term.columns(), state.term.screen_lines()) == (size.columns, size.lines) {
                return;
            }
            state.term.resize(size);
        }
        self.pty.resize(size.columns, size.lines);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velora_core::config::Config as Options;

    fn state() -> State {
        let shared = Shared { events: Mutex::default(), wake: Box::new(|| {}), asked: AtomicBool::new(false) };
        State::new(&Options::default().terminal, Size { columns: 40, lines: 6 }, Proxy(Arc::new(shared)))
    }

    const PROMPT_TEXT: &str = "\x1b]133;A\x07yo@pc:~$ \x1b]133;B\x07";

    #[test]
    fn it_knows_what_the_user_writes() {
        let mut s = state();
        s.feed(format!("hola\r\n{PROMPT_TEXT}").as_bytes());
        assert_eq!(s.typed(), None);
        s.feed(b"git st");
        assert_eq!(s.typed().as_deref(), Some("git st"));
        // With the cursor in the middle there is nothing to complete.
        s.feed(b"\x1b[3D");
        assert_eq!(s.typed(), None);
        s.feed(b"\x1b[3C\r\n\x1b]133;C\x07");
        assert_eq!((s.running, s.commands[0].text.as_str()), (true, "git st"));
        s.feed(format!("salida\r\n\x1b]133;D;1\x07{PROMPT_TEXT}").as_bytes());
        assert_eq!((s.running, s.commands[0].ok, s.commands.len()), (false, Some(false), 2));
        assert_eq!(s.last_output().as_deref(), Some("salida"));
        assert_eq!(s.finished.len(), 1);
    }

    #[test]
    fn it_finds_the_prompt_when_the_console_draws_it_again() {
        let mut s = state();
        s.feed(format!("{PROMPT_TEXT}car").as_bytes());
        s.feed(b"\x1b[2J\x1b[Hyo@pc:~$ cargo");
        assert_eq!(s.typed().as_deref(), Some("cargo"));
    }

    #[test]
    fn long_commands_wrap_and_prompts_are_found_in_the_history() {
        let mut s = state();
        s.feed(PROMPT_TEXT.as_bytes());
        let long = "echo ".to_owned() + &"x".repeat(50);
        s.feed(long.as_bytes());
        assert_eq!(s.typed().as_deref(), Some(long.as_str()));
        s.feed(b"\r\n\x1b]133;C\x07");
        for n in 0..20 {
            s.feed(format!("{n}\r\n").as_bytes());
        }
        s.feed(format!("\x1b]133;D;0\x07{PROMPT_TEXT}").as_bytes());
        assert_eq!(s.commands[0].ok, Some(true));
        let here = s.next_prompt(Line(6), false).unwrap();
        let before = s.next_prompt(here, false).unwrap();
        assert_eq!((s.prompt_in(here), s.prompt_in(before)), (Some(1), Some(0)));
        assert_eq!(s.next_prompt(before, true), Some(here));
        // They survive a change of width.
        s.term.resize(Size { columns: 25, lines: 8 });
        assert_eq!(s.prompt_in(s.next_prompt(Line(8), false).unwrap()), Some(1));
    }

    /// The real thing, without a window: PowerShell as Linux, in its hidden console.
    #[test]
    fn powershell_runs_with_the_look_of_linux() {
        let options = Options::default().terminal;
        let (command, mut variables) = crate::shell::command(&options, &options.shell);
        variables.push(("VELORA_NO_HISTORY", "1".into()));
        let session = Session::start(&command, Some("C:\\Windows"), &variables, &options, Size { columns: 100, lines: 30 }, || {}).unwrap();
        let wait = |what: &str, ready: &dyn Fn(&State) -> bool| {
            let start = Instant::now();
            while !ready(&session.state()) {
                for event in session.events() {
                    if let Event::PtyWrite(text) = event {
                        session.pty.write(text);
                    }
                }
                let s = session.state();
                let screen = s.term.bounds_to_string(Point::new(s.term.topmost_line(), Column(0)), Point::new(Line(29), Column(99)));
                drop(s);
                assert!(start.elapsed() < Duration::from_secs(20), "{what}:\n{screen}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait("prompt", &|s| s.commands.len() == 1);
        assert_eq!(session.state().folder.as_deref(), Some("C:\\Windows"));
        session.pty.write("echo uno; false_command_here");
        wait("typed", &|s| s.typed().as_deref() == Some("echo uno; false_command_here"));
        session.pty.write("\r");
        wait("failed", &|s| s.commands.len() == 2 && s.commands[0].ok == Some(false));
        session.pty.write("echo dos\r");
        wait("worked", &|s| s.commands.len() == 3 && s.commands[1].ok == Some(true));
        assert_eq!(session.state().last_output().as_deref(), Some("dos"));
        assert!(!session.pty.is_busy());
    }
}
