# Velora Terminal

Minimal terminal with PowerShell underneath and a Linux look. It has no menus or status bar: everything is done with the keyboard, with right click or from the palette (`Ctrl+Shift+P`).

`velora-terminal.exe [folder] [--shell powershell|wsl|bash|cmd]`

| File | What it does |
| --- | --- |
| `window.rs` | The window: tabs, panes, mouse, keyboard and search |
| `actions.rs` | Everything that can be done, its shortcuts and the palette |
| `paint.rs`, `boxes.rs` | Draw the text cell by cell, and lines and blocks |
| `session.rs` | A shell and what it has written |
| `pty.rs` | The windowless console (ConPTY) it runs in, which starts in the background |
| `early.rs` | What is seen until the shell is there: its prompt and what is already being typed |
| `marks.rs` | Where each command starts and how it ends (OSC 133) |
| `shell.rs`, `linux.ps1` | Which shell is opened, and what makes PowerShell look like Linux |
| `keys.rs`, `links.rs`, `panes.rs` | What each key sends, links and splits |

Emulation is by [`alacritty_terminal`](https://crates.io/crates/alacritty_terminal). The color schemes are in `velora-core/src/schemes.rs`.

`linux.ps1` is loaded after your profile and only lives in that window. It uses the Linux tools that come with Git for Windows; without it, PowerShell provides the most common ones. `ls`, `cat`, `cp`, `mv` and `rm` are still PowerShell's if used with its parameters (`ls -Recurse`) or if `ls` is followed by something that expects objects (`ls | where …`).
