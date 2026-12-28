//! What is seen while the shell starts, which takes it a moment.
//!
//! The keys go to the console at once, and wait in it until someone reads them. Meanwhile this shows how it is going to
//! look: the prompt, and what the user writes after it. When the shell is there it has the same in the same place.

use crate::session::{Size, State};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use velora_core::config::TerminalOptions;
use velora_core::win;

pub struct Early {
    prompt: String,
    /// With a line for each command that is already on its way.
    text: String,
    ready: Option<Instant>,
    drawn: Option<((usize, usize), State)>,
}

/// If what the shell shows is never the same, such as when a list of options is open.
const PATIENCE: Duration = Duration::from_millis(500);

impl Early {
    pub fn new(options: &TerminalOptions, shell: &str, folder: Option<&str>) -> Self {
        Self { prompt: prompt(options, shell, folder), text: String::new(), ready: None, drawn: None }
    }

    /// The user has written something, which is already on its way to the console.
    pub fn wrote(&mut self, sent: &str) {
        for c in sent.chars() {
            match c {
                '\x7f' if !self.line().is_empty() => drop(self.text.pop()),
                '\r' => self.text.push('\n'),
                // The rest of a key that writes nothing.
                '\x1b' => break,
                c if !c.is_control() => self.text.push(c),
                _ => {}
            }
        }
        self.drawn = None;
    }

    /// What there is in the line that is being written.
    pub fn line(&self) -> &str {
        self.text.rsplit('\n').next().unwrap_or_default()
    }

    /// Whether the real one can already be seen.
    pub fn is_over(&mut self, real: &State) -> bool {
        if real.commands.is_empty() {
            return real.ended || real.has_spoken();
        }
        let ready = *self.ready.get_or_insert_with(Instant::now);
        self.text.is_empty() || real.running || real.commands.len() > 1 || real.typed().as_deref() == Some(&self.text) || ready.elapsed() > PATIENCE
    }

    /// Whether it only waits for the shell to show the same.
    pub fn is_ending(&self) -> bool {
        self.ready.is_some()
    }

    pub fn picture(&mut self, options: &TerminalOptions, size: (usize, usize)) -> &State {
        if self.drawn.as_ref().is_none_or(|(s, _)| *s != size) {
            let lines: Vec<String> = self.text.split('\n').map(dressed).collect();
            let text = format!("\x1b]133;A\x07{}\x1b]133;B\x07{}", self.prompt, lines.join("\r\n"));
            self.drawn = Some((size, State::of(options, Size { columns: size.0, lines: size.1 }, &text)));
        }
        &self.drawn.as_ref().unwrap().1
    }
}

/// With the colours the shell gives to a command.
fn dressed(line: &str) -> String {
    let mut out = String::new();
    let (mut first, mut quote) = (true, None);
    for word in line.split_inclusive(' ') {
        let start = word.chars().next();
        let color = match start {
            _ if quote.is_some() => "\x1b[33m",
            Some(' ') | None => "",
            _ if std::mem::take(&mut first) => "\x1b[92m",
            Some('-') => "\x1b[36m",
            Some('"' | '\'') => "\x1b[33m",
            Some('$') => "\x1b[96m",
            _ if word.trim_end().parse::<f64>().is_ok() => "\x1b[95m",
            _ => "\x1b[37m",
        };
        // A text between quotes can have spaces.
        for c in word.chars().filter(|c| matches!(c, '"' | '\'')) {
            quote = if quote == Some(c) { None } else { quote.or(Some(c)) };
        }
        let (text, space) = if quote.is_some() { (word, "") } else { (word.trim_end(), &word[word.trim_end().len()..]) };
        out += &format!("{color}{text}\x1b[0m{space}");
    }
    out
}

/// The same `linux.ps1` makes, or nothing when it cannot be known.
fn prompt(options: &TerminalOptions, shell: &str, folder: Option<&str>) -> String {
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let Some(folder) = folder else { return String::new() };
    match shell {
        "cmd" => return format!("\x1b[1;34m{folder}\x1b[0m> "),
        "wsl" | "bash" | "custom" => return String::new(),
        _ => {}
    }
    let admin = win::is_administrator();
    let place = shown(folder, &home);
    let branch = branch(Path::new(folder));
    match options.prompt.as_str() {
        "own" => String::new(),
        "short" => {
            let tail = if place.len() > 1 { place.rsplit('/').next().unwrap_or_default() } else { &place };
            let branch = branch.map(|b| format!("\x1b[0;90m on \x1b[0;35m{b}")).unwrap_or_default();
            format!("\x1b[1;34m{tail}{branch} \x1b[1;32m\u{276F}\x1b[0m ")
        }
        _ => {
            let name = |variable| std::env::var(variable).unwrap_or_default().to_lowercase();
            let branch = branch.map(|b| format!("\x1b[0;33m ({b})")).unwrap_or_default();
            let (color, sign) = if admin { ("31", '#') } else { ("32", '$') };
            format!("\x1b[1;{color}m{}@{}\x1b[0m:\x1b[1;34m{place}{branch}\x1b[0m{sign} ", name("USERNAME"), name("COMPUTERNAME"))
        }
    }
}

/// A folder as Linux would say it.
fn shown(folder: &str, home: &str) -> String {
    let below = folder.get(..home.len()).filter(|start| !home.is_empty() && start.eq_ignore_ascii_case(home)).map(|_| &folder[home.len()..]);
    let text = match (below, folder.as_bytes()) {
        (Some(""), _) => "~".to_owned(),
        (Some(rest), _) if rest.starts_with('\\') => format!("~{rest}"),
        (_, [letter, b':', ..]) if letter.is_ascii_alphabetic() => format!("/{}{}", letter.to_ascii_lowercase() as char, folder[2..].trim_end_matches('\\')),
        _ => folder.to_owned(),
    };
    text.replace('\\', "/")
}

/// The branch of the repository a folder is in.
fn branch(folder: &Path) -> Option<String> {
    let head = folder.ancestors().find_map(|dir| {
        let mut git: PathBuf = dir.join(".git");
        if git.is_file() {
            let link = std::fs::read_to_string(&git).ok()?;
            git = dir.join(link.trim().strip_prefix("gitdir:")?.trim());
        }
        std::fs::read_to_string(git.join("HEAD")).ok()
    })?;
    let head = head.trim();
    Some(head.strip_prefix("ref: refs/heads/").map_or_else(|| head.chars().take(7).collect(), str::to_owned))
}

/// What was written after a command that had not run yet. PowerShell takes several lines at once for something pasted,
/// and would make them a single command, so each one waits for its prompt.
#[derive(Default)]
pub struct Held {
    text: String,
    /// Commands that are already on their way.
    sent: usize,
}

impl Held {
    /// What can go now, of something that has just been written. `early`: the shell is not there yet.
    pub fn pass(&mut self, text: &str, early: bool) -> String {
        self.text += text;
        if self.sent > 0 { String::new() } else { self.next(early) }
    }

    /// The next line, once there is a prompt for it. Or everything, if what is running may want it.
    pub fn release(&mut self, prompts: usize, running: Option<Duration>) -> String {
        match running {
            _ if self.sent == 0 => String::new(),
            Some(time) if time > Duration::from_millis(400) => {
                self.sent = 0;
                std::mem::take(&mut self.text)
            }
            None if prompts > self.sent => self.next(true),
            _ => String::new(),
        }
    }

    pub fn is_waiting(&self) -> bool {
        self.sent > 0
    }

    fn next(&mut self, count: bool) -> String {
        let end = self.text.find('\r').map(|i| i + 1).filter(|_| count);
        match end {
            Some(end) => {
                self.sent += 1;
                self.text.drain(..end).collect()
            }
            None => {
                self.sent = 0;
                std::mem::take(&mut self.text)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velora_core::config::Config;

    #[test]
    fn folders_are_said_as_in_the_script() {
        let home = r"C:\Users\Ana";
        for (folder, expected) in [
            (r"C:\Users\Ana", "~"),
            (r"C:\Users\Ana\Docs\x", "~/Docs/x"),
            (r"C:\Users\Anabel", "/c/Users/Anabel"),
            (r"D:\", "/d"),
            (r"C:\Windows", "/c/Windows"),
            (r"\\server\share", "//server/share"),
        ] {
            assert_eq!(shown(folder, home), expected, "{folder}");
        }
    }

    #[test]
    fn what_is_written_before_the_shell_is_seen() {
        let options = Config::default().terminal;
        let mut early = Early::new(&options, "powershell", Some(r"C:\Windows"));
        ["g", "i", "x", "\x7f", "t", " ", "s", "\x1b[37;75;0;1;256;1_"].iter().for_each(|k| early.wrote(k));
        assert_eq!(early.line(), "git s");
        // Suggestions come from what this shows, as with the real one.
        assert_eq!(early.picture(&options, (100, 30)).typed().as_deref(), Some("git s"));
        early.wrote("\r");
        early.wrote("\x7f");
        early.wrote("ls");
        assert_eq!((early.line(), early.text.as_str()), ("ls", "git s\nls"));
    }

    #[test]
    fn each_line_waits_for_its_prompt() {
        let mut held = Held::default();
        // Without a command on its way, everything goes at once.
        assert_eq!((held.pass("l", true).as_str(), held.pass("s", true).as_str()), ("l", "s"));
        assert_eq!(held.pass("\r", true), "\r");
        assert_eq!((held.pass("cd x\r", true).as_str(), held.pass("dir", true).as_str()), ("", ""));
        // The first prompt was for the first one.
        assert_eq!(held.release(1, None), "");
        assert_eq!(held.release(1, Some(Duration::from_millis(50))), "");
        assert_eq!(held.release(2, None), "cd x\r");
        assert_eq!(held.release(2, None), "");
        assert_eq!(held.release(3, None), "dir");
        assert!(!held.is_waiting());
        assert_eq!(held.pass("\r", false), "\r");
        assert_eq!(held.pass("more", false), "more");
        // A program that asks something gets what was already written.
        let mut held = Held::default();
        held.pass("python\r", true);
        held.pass("1+1\r", true);
        assert_eq!(held.release(1, Some(Duration::from_secs(1))), "1+1\r");
        assert_eq!(held.pass("2", false), "2");
    }

    #[test]
    fn it_ends_when_the_real_one_shows_the_same() {
        let options = Config::default().terminal;
        let size = Size { columns: 60, lines: 8 };
        let prompt = "\x1b]133;A\x07$ \x1b]133;B\x07";
        let mut early = Early::new(&options, "powershell", Some(r"C:\Windows"));
        early.wrote("ls");
        assert!(!early.is_over(&State::of(&options, size, "")));
        assert!(!early.is_over(&State::of(&options, size, prompt)) && early.is_ending());
        assert!(early.is_over(&State::of(&options, size, &format!("{prompt}ls"))));
        // A message of the profile has to be read.
        assert!(early.is_over(&State::of(&options, size, "Hello")) );
    }
}
