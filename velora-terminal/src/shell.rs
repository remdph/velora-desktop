//! Which program runs in the terminal, and how it is started.

use std::path::{Path, PathBuf};
use velora_core::config::TerminalOptions;
use velora_core::log;

/// What makes PowerShell look like Linux.
const LINUX: &str = include_str!("linux.ps1");

/// A program in the folders of the system, by its name.
fn find(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|folder| folder.join(name)).find(|p| p.is_file())
}

fn git_bash() -> Option<PathBuf> {
    let git = find("git.exe").and_then(|g| Some(g.parent()?.parent()?.join("bin\\bash.exe")));
    let usual = std::env::var_os("ProgramFiles").map(|p| Path::new(&p).join("Git\\bin\\bash.exe"));
    git.into_iter().chain(usual).find(|p| p.is_file())
}

/// Leaves the script where PowerShell can read it. Another version of Velora may have left its own.
fn script() -> Option<PathBuf> {
    let path = log::data_dir().join("terminal-linux.ps1");
    // With its mark, or Windows PowerShell would not read it as UTF-8.
    let text = format!("\u{FEFF}{LINUX}");
    if std::fs::read_to_string(&path).is_ok_and(|t| t == text) {
        return Some(path);
    }
    std::fs::write(&path, text).inspect_err(|e| log!("terminal script: {e}")).ok()?;
    Some(path)
}

/// The shells there are here, to choose from.
pub fn installed() -> Vec<(&'static str, &'static str)> {
    let all = [
        ("powershell", "PowerShell", true),
        ("wsl", "Linux (WSL)", find("wsl.exe").is_some()),
        ("bash", "Git Bash", git_bash().is_some()),
        ("cmd", "cmd", true),
    ];
    all.into_iter().filter(|(_, _, there)| *there).map(|(id, name, _)| (id, name)).collect()
}

/// The command line of a shell and the variables it needs.
pub fn command(options: &TerminalOptions, shell: &str) -> (String, Vec<(&'static str, String)>) {
    let mut variables = vec![("TERM_PROGRAM", "Velora".to_owned()), ("COLORTERM", "truecolor".to_owned())];
    let line = match shell {
        "custom" if !options.command.trim().is_empty() => options.command.clone(),
        "wsl" => "wsl.exe".into(),
        "bash" => match git_bash() {
            Some(bash) => {
                variables.push(("CHERE_INVOKING", "1".into()));
                format!("\"{}\" --login -i", bash.display())
            }
            None => "powershell.exe -NoLogo".into(),
        },
        "cmd" => {
            // The marks go in the prompt, which is all that can be changed here.
            let prompt = "$E]133;D$E\\$E]9;9;$P$E\\$E]133;A$E\\$E[1;34m$P$E[0m$G $E]133;B$E\\";
            variables.push(("PROMPT", prompt.into()));
            "cmd.exe".into()
        }
        _ => {
            let newest = if shell == "powershell" { None } else { find("pwsh.exe") };
            let program = newest.map_or("powershell.exe".to_owned(), |p| format!("\"{}\"", p.display()));
            variables.push(("VELORA_PROMPT", options.prompt.clone()));
            variables.push(("VELORA_LINUX", if options.linux { "1" } else { "0" }.into()));
            match script() {
                Some(script) => {
                    variables.push(("VELORA_SCRIPT", script.to_string_lossy().into_owned()));
                    // Read as text, so that it runs whatever the policy about scripts is, which stays as it was.
                    let run = ". ([scriptblock]::Create([IO.File]::ReadAllText($env:VELORA_SCRIPT)))";
                    format!("{program} -NoLogo -NoExit -Command \"{run}\"")
                }
                None => format!("{program} -NoLogo"),
            }
        }
    };
    (line, variables)
}

/// A folder to start in that exists.
pub fn folder(wanted: Option<&str>, options: &TerminalOptions) -> Option<String> {
    let home = || std::env::var("USERPROFILE").ok();
    wanted
        .map(str::to_owned)
        .into_iter()
        .chain(Some(options.folder.clone()).filter(|f| !f.trim().is_empty()))
        .map(|f| match (f.strip_prefix('~'), home()) {
            (Some(rest), Some(home)) => home + rest,
            _ => f,
        })
        .chain(home())
        .find(|f| Path::new(f).is_dir())
}
