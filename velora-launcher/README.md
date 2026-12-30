# Velora Launcher

What people download to have Velora: `VeloraSetup.exe`. It is about a megabyte, shows a bar, brings the last version from the releases on GitHub and opens the installer of that version, which does the rest.

**It is published once, and every release carries the very same file.** Windows learns to trust a program file by file, so one that never changes gathers that trust, while a new installer in each version would always start from nothing.

For that reason it knows as little as possible:

1. It reads `velora.json` from the last release: the files there are, with the SHA-256 of each.
2. It compares them with those already installed, and brings only the ones that are missing or different. If the connection breaks, it goes on from where it was.
3. It checks each file. One that is not byte by byte the one in the list is not used.
4. It opens `velora-setup.exe`, the new one or the one that was there if it has not changed, with everything it was told itself:

| It passes | Meaning |
| --- | --- |
| `--from <folder>` | Where the files are, with their `velora.json` |
| `--at <0 to 1>` | How much of the bar is done |

These two and the format of `velora.json` cannot change without a new launcher. Anything else can: how Velora is installed is in [`velora-setup`](../velora-setup/), which comes in every version.

`published.sha256` has the hash of the file that was published. From then on `installer.ps1` accepts no other. It is in `dist\launcher`, and in any release.
