# Velora Search

Search and launcher. It stays in the background so that it opens instantly, and Velora Desktop starts and closes it.

| File | What it does |
| --- | --- |
| `keys.rs` | `Win+Space`: registers it, or intercepts it if Windows already uses it |
| `files.rs` | In-memory index of file names |
| `apps.rs` | Installed applications, categories and usage |
| `installed.rs` | What the list of Windows does not know yet, and the notice when something is installed or removed |
| `rank.rs` | Result ordering |
| `calc.rs` | Calculations and units |
| `page.rs` | What is shown in each mode and where |
| `window.rs` | The window |

Options: `--open`, `--apps`, `--files`, `--ai`, `--quit`.
