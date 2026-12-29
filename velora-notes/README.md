# Velora Notes

Notes that work like those of a Mac, in a window like those of Windows.

`velora-notes.exe [--new | <text or Markdown file>]`

| File | What it does |
| --- | --- |
| `notes.rs` | The window: folders, the list, the note, the toolbar, keyboard and mouse |
| `document.rs` | What a note is: lines with a style, lists, tables, pictures. Editing, undo, and reading and writing Markdown, HTML and text |
| `paper.rs` | Lays a note out, draws it, and knows what is under the mouse |
| `library.rs` | The notes on the disk: folders, tags, order, and the deleted ones |
| `safe.rs` | Notes with a password |

## Where notes are

Each one is a JSON file in `%LOCALAPPDATA%\Velora\notes`, or in the folder of *Settings → Notes*; its pictures and files are in `files\<note>`. Nothing is kept anywhere else, and nothing is sent.

A deleted note goes to *Recently deleted*, and is erased after 30 days.

## Notes with a password

There is one password for all of them. A locked note is written with AES-256-GCM, with a key made from the password with PBKDF2 (SHA-256, 600 000 times). Its title is still seen in the list, as on a Mac. **Without the password it cannot be read, and there is no way of recovering it.** Notes with files attached cannot be locked.

## While writing

| Write | And it becomes |
| --- | --- |
| `* `, `- `, `1. ` | A list |
| `[] ` | A list of things to do |
| `#word` | A tag, which appears in the sidebar |
| `>>` | A link to another note |
| `12*3=` | The answer |
