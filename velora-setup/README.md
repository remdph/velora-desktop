# Velora Setup

The installer: a single file that copies Velora, starts it and closes. It only shows a progress bar. It does not ask for administrator rights, because everything stays in the user's folder.

| File | What it does |
| --- | --- |
| `window.rs` | The logo, the bar and the message if something fails |
| `install.rs` | Copies, registers, starts and uninstalls |
| `payload.rs` | The programs, compressed inside the installer |

## Building the installer

From the repository root:

```powershell
.\installer.ps1         # for testing
.\installer.ps1 -Public # for a release
```

For a release, the result is `dist\public\Velora-<version>-setup.exe`. For a test it is `dist\Velora-<version>-dev-setup.exe`, so that it does not overwrite the published one. Each has its SHA-256 next to it. The version is the one in `Cargo.toml`.

## What it leaves on the computer

| What | Where |
| --- | --- |
| Programs | `%LOCALAPPDATA%\Programs\Velora` |
| Entry in installed apps | `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Velora` |
| Shortcut | Start menu > Velora |

If shortcuts in administrator programs were allowed, there is also a copy of `velora-keys.exe` in `Program Files\Velora` and a scheduled task. On uninstall, Windows asks for permission to remove them.

Starting with Windows (your user's `Shell` value) and the default file explorer are turned on by Velora when it opens, according to its configuration. Uninstalling removes them.

- **Updating** means running a newer installer. Velora can be open: the new version takes over from the old one, and if something fails while copying, the previous one stays.
- **Uninstalling** gives the desktop back to Windows and deletes the programs and what was registered. Configuration and themes (`%LOCALAPPDATA%\Velora`) are kept.

## Options

| Option | Effect |
| --- | --- |
| `--folder <folder>` | Installs somewhere else |
| `--no-start` | Does not start Velora when done |
| `--uninstall` | Uninstalls. This is what Windows runs |
| `--pack <folder> <file>` | Creates an installer with the programs in a folder |

`velora-ffmpeg.exe` and `velora-pdfium.dll` are not part of Velora: each comes with its license, `velora-ffmpeg-license.txt` and `velora-pdfium-license.txt`, which are also installed. Do not remove a program without removing its license, or the other way round. The license of Velora (`velora-desktop-license.txt`) and the notices of its libraries (`velora-libraries-license.txt`, gathered by `licenses.ps1`) go with them.

The installer refuses to package a program that needs a DLL that does not come with Windows: it would start on this computer, but not on others.

The programs are stored as a resource of the installer, not appended to the end of the file.
