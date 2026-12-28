//! Finds in the output what the shell tells the terminal about itself: when a command starts and ends, and
//! the folder it is in. These are the sequences other modern terminals use, so any shell that already sends
//! them works too.

#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    /// The prompt begins.
    Prompt,
    /// The prompt ends, and what the user writes begins.
    Input,
    /// The command begins to run.
    Run,
    /// It ended, well or not.
    Done(Option<i32>),
    Folder(String),
}

/// Splits the output at each mark. Sequences can be cut anywhere between two reads.
#[derive(Default)]
pub struct Marks {
    /// The beginning of a sequence that has not ended yet.
    pending: Vec<u8>,
}

/// Longer ones are not for us.
const LONGEST: usize = 4096;

impl Marks {
    /// Calls `text` with what goes to the screen and `mark` with each mark, in order.
    pub fn feed<T>(&mut self, data: &[u8], to: &mut T, text: fn(&mut T, &[u8]), mark: fn(&mut T, Mark)) {
        let joined;
        let mut rest = if self.pending.is_empty() {
            data
        } else {
            joined = [std::mem::take(&mut self.pending).as_slice(), data].concat();
            &joined[..]
        };
        let mut from = 0;
        while let Some(start) = rest[from..].iter().position(|b| *b == 0x1B).map(|i| i + from) {
            let body = &rest[start..];
            if body.len() == 1 || body.starts_with(b"\x1b]") && end(body).is_none() && body.len() < LONGEST {
                // Not complete: it waits for the next part.
                if start > 0 {
                    text(to, &rest[..start]);
                }
                self.pending = body.to_vec();
                return;
            }
            if let Some((inner, length)) = body.starts_with(b"\x1b]").then(|| end(body)).flatten()
                && let Some(found) = read(&body[2..inner])
            {
                if start > 0 {
                    text(to, &rest[..start]);
                }
                mark(to, found);
                (rest, from) = (&body[length..], 0);
                continue;
            }
            from = start + 1;
        }
        if !rest.is_empty() {
            text(to, rest);
        }
    }
}

/// Where the contents of a sequence end, and where the sequence does.
fn end(body: &[u8]) -> Option<(usize, usize)> {
    let at = body.iter().skip(2).position(|b| matches!(b, 0x07 | 0x1B))? + 2;
    match body[at] {
        0x07 => Some((at, at + 1)),
        _ if body.get(at + 1) == Some(&b'\\') => Some((at, at + 2)),
        _ if body.len() == at + 1 => None,
        // Another sequence cut this one.
        _ => Some((at, at)),
    }
}

fn read(contents: &[u8]) -> Option<Mark> {
    let text = std::str::from_utf8(contents).ok()?;
    let (code, rest) = text.split_once(';')?;
    match code {
        "133" | "633" => {
            let mut parts = rest.split(';');
            match parts.next()? {
                "A" => Some(Mark::Prompt),
                "B" => Some(Mark::Input),
                "C" => Some(Mark::Run),
                "D" => Some(Mark::Done(parts.next().and_then(|c| c.parse().ok()))),
                "P" => parts.next()?.strip_prefix("Cwd=").map(|f| Mark::Folder(f.to_owned())),
                _ => None,
            }
        }
        // The way of ConEmu and Windows Terminal, and the way of Linux.
        "9" => rest.strip_prefix("9;").map(|f| Mark::Folder(f.trim_matches('"').to_owned())),
        "7" => {
            let path = rest.strip_prefix("file://")?;
            let path = &path[path.find('/')?..];
            Some(Mark::Folder(path.to_owned()))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(parts: &[&str]) -> Vec<String> {
        let mut marks = Marks::default();
        let mut out: Vec<String> = Vec::new();
        for part in parts {
            marks.feed(
                part.as_bytes(),
                &mut out,
                |out, t| out.push(String::from_utf8_lossy(t).into_owned()),
                |out, m| out.push(format!("{m:?}")),
            );
        }
        out
    }

    #[test]
    fn marks_come_in_their_place() {
        assert_eq!(run(&["hola\x1b]133;D;1\x07\x1b]133;A\x1b\\$ \x1b]133;B\x07"]), ["hola", "Done(Some(1))", "Prompt", "$ ", "Input"]);
        assert_eq!(run(&["\x1b]9;9;C:\\Users\x07x"]), ["Folder(\"C:\\\\Users\")", "x"]);
    }

    #[test]
    fn a_mark_can_come_in_pieces() {
        let whole = "a\x1b]133;C\x1b\\b";
        for cut in 1..whole.len() {
            let got = run(&[&whole[..cut], &whole[cut..]]);
            let text: String = got.iter().filter(|p| *p != "Run").map(String::as_str).collect();
            assert_eq!((text.as_str(), got.iter().filter(|p| *p == "Run").count()), ("ab", 1), "cut at {cut}: {got:?}");
        }
    }

    #[test]
    fn everything_else_goes_through_untouched() {
        let text = "\x1b[31mrojo\x1b[0m\x1b]0;titulo\x07\x1b]8;;http://a\x1b\\enlace\x1b]8;;\x1b\\";
        assert_eq!(run(&[text]).concat(), text);
        let parts: Vec<String> = text.chars().map(String::from).collect();
        assert_eq!(run(&parts.iter().map(String::as_str).collect::<Vec<_>>()).concat(), text);
    }
}
