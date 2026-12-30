# Velora Setup

The installer: it puts Velora in its place, starts it and closes. It only shows a progress bar. It does not ask for administrator rights, because everything stays in the user's folder.

It works in two ways. [`velora-launcher`](../velora-launcher/) and the updates of Velora download what changes and open it with `--from`. And `Velora-<version>-setup.exe` is the same program with everything inside, to install without a connection. Versions up to 0.4.0 also update with that one.

| File | What it does |
| --- | --- |
| `install.rs` | Copies, registers, starts and uninstalls |
| `payload.rs` | The programs inside the complete installer |
| `release.rs` | Prepares a version to be published |

The logo, the bar and the message if something fails are in `velora-core/src/progress.rs`, because the launcher shows the same.

## Preparing a version

From the repository root:

```powershell
.\installer.ps1         # for testing, in dist\dev
.\installer.ps1 -Public # for a release, in dist\public\<version>
```

| File | What it is |
| --- | --- |
| `VeloraSetup.exe` | The launcher. Always the same file |
| `velora.json` | The files of this version, with the size and SHA-256 of each, and where they are in the pack |
| `Velora-<version>.pack` | The programs, compressed together and one by one. Whoever downloads takes the stretches that are the least |
| `Velora-<version>-setup.exe` | The complete installer |

The version is `release` in `Cargo.toml`. It is not compiled into the programs: they read it from the `velora.json` next to them. So a program whose code does not change comes out the same in the next version, except for its date and what joins it to its symbols. `release.rs` looks at the rest, and when it has already been published it takes that copy from `dist\store`, byte by byte. The version in the properties of a file is the one in which it last changed.

A change in `velora-core` reaches the programs that use that part of it, which may be two or almost all.

## What it leaves on the computer

| What | Where |
| --- | --- |
| Programs | `%LOCALAPPDATA%\Programs\Velora` |
| Entry in installed apps | `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Velora` |
| Shortcut | Start menu > Velora |

If shortcuts in administrator programs were allowed, there is also a copy of `velora-keys.exe` in `Program Files\Velora` and a scheduled task. On uninstall, Windows asks for permission to remove them.

Starting with Windows (your user's `Shell` value) and the default file explorer are turned on by Velora when it opens, according to its configuration. Uninstalling removes them.

- **Updating** replaces the files that are different. Velora can be open: the new version takes over from the old one, and if something fails while copying, the previous one stays.
- **Uninstalling** gives the desktop back to Windows and deletes the programs and what was registered. Configuration and themes (`%LOCALAPPDATA%\Velora`) are kept.

## Options

| Option | Effect |
| --- | --- |
| `--folder <folder>` | Installs somewhere else |
| `--no-start` | Does not start Velora when done |
| `--uninstall` | Uninstalls. This is what Windows runs |
| `--from <folder>` | Takes what is new from a folder with its `velora.json`, and not from inside |
| `--at <0 to 1>` | Where the bar begins |
| `--gather`, `--publish`, `--mark` | What `installer.ps1` and `update.ps1` use to prepare a version |

`velora-ffmpeg.exe` and `velora-pdfium.dll` are not part of Velora: each comes with its license, `velora-ffmpeg-license.txt` and `velora-pdfium-license.txt`, which are also installed. Do not remove a program without removing its license, or the other way round. The license of Velora (`velora-desktop-license.txt`) and the notices of its libraries (`velora-libraries-license.txt`, gathered by `licenses.ps1`) go with them.

The installer refuses to package a program that needs a DLL that does not come with Windows: it would start on this computer, but not on others.

In the complete installer the programs are a resource, and are not appended to the end of the file.
