<div align="center">

# Velora Desktop

### A desktop environment for Windows, written entirely in Rust.

**The look of Windows. The feel of macOS. Not a theme — a real shell that replaces `explorer.exe`.**

**Made with Rust and a lot of Direct2D. Native, fast, and it looks great.**

[![License: GPL-3.0](https://img.shields.io/badge/License-GPL--3.0-2d8cf0.svg)](LICENSE)
[![Platform: Windows 10 & 11](https://img.shields.io/badge/Windows-10%20%26%2011-0078d6.svg)](#install)
[![Built with Rust](https://img.shields.io/badge/Built%20with-Rust%20100%25-dea584.svg)](#build-from-source)
[![Version 0.7.0](https://img.shields.io/badge/version-0.7.0-22a56b.svg)](https://github.com/remdph/velora-desktop/releases)
[![11 languages](https://img.shields.io/badge/languages-11-8a63d2.svg)](#languages)

**🌐 [velora-desktop.dev](https://velora-desktop.dev)**

![Stage mode: turning it on, going from one app to another, and putting two together](docs/images/stage.webp)

**[Stage mode](#stage-mode)** — one app in the middle, the others waiting at the side

![Dragging a window into another desktop in the overview](docs/images/spaces.webp)

**[The overview](#spaces--windows)** — every window and every desktop, one drag away

</div>

---

Velora is a complete graphical shell for Windows. It shuts down the Windows desktop (`explorer.exe`) and takes its place: it paints your wallpaper and icons, a macOS-style **menu bar** along the top and a floating **Dock** along the bottom, and it brings its own file manager, terminal, settings, screenshot tool, notes, calculator, camera, resource monitor, PDF viewer, window switcher, virtual desktops and search — each a separate native executable, all sharing one Direct2D rendering core.

Nothing here is a web view or an Electron wrapper. Every pixel is drawn in Rust with Direct2D, and on Windows 11 every window uses the real acrylic material. Everything that stays running — desktop, Dock, spaces, search, keyboard and agents — takes about 150 MB of private memory in total (measured on one Windows 11 PC with a 4K screen). You keep Windows' colours, fonts and translucency; you gain the Dock, the spaces, the keyboard model and the polish of a Mac.

> **Status: 0.7.0, an early public release.** See the [changelog](CHANGELOG.md). It runs as a daily desktop on Windows 11 and Windows 10 22H2. See [Install](#install) for what SmartScreen and antivirus may say.

<div align="center">

![Velora in dark mode: Files, Monitor and Terminal, with the status bar and the Dock](docs/images/hero-dark.webp)
![The same desktop in light mode](docs/images/hero-light.webp)

</div>

## Table of contents

- [Highlights](#highlights)
- [Install](#install)
- [The applications](#the-applications)
- [Search & AI](#search--ai) · [Terminal](#terminal) · [Spaces & windows](#spaces--windows) · [Stage mode](#stage-mode) · [Keyboard](#keyboard) · [Capture](#capture) · [Monitor](#monitor) · [Preview](#preview) · [Notes](#notes) · [Calculator & Camera](#calculator--camera) · [Store](#store) · [Panels](#status-bar-panels) · [Settings](#settings)
- [Languages](#languages)
- [Themes](#themes)
- [Build from source](#build-from-source)
- [How the shell switch works](#how-the-shell-switch-works)
- [Known limitations](#known-limitations)
- [Automatic updates](#automatic-updates)
- [Data & privacy](#data--privacy)
- [License & third-party software](#license--third-party-software)

## Highlights

| | |
| --- | --- |
| 🦀 **100% Rust, 0% web.** Direct2D rendering, native Win32 windows, real DWM acrylic. No Electron, no Chromium, no WebView. | 🪟 **Keeps the Windows look.** Your accent colour, Segoe UI, light/dark mode and transparency — Velora follows them, and switching a Velora theme switches Windows too. |
| 🍎 **macOS where it matters.** A top menu bar, a floating Dock with window previews, Mission-Control spaces, **stage mode**, `Cmd`-key shortcuts, Spotlight-style search and Quick Look. | 🔌 **Drop-in, reversible.** One installer, no admin required. Switch back to the Windows desktop any time with `Ctrl+Alt+Shift+V`. Uninstall restores Explorer and keeps your settings. |
| ⌨️ **A keyboard that travels.** Turn a Windows keyboard into a Mac layout (`Alt`→`Cmd`), or plug in a real Apple keyboard and pick its layout. Per-device, with the full macOS shortcut set. | 🤖 **AI built in.** Press `Tab` in search to hand a task to Claude Code, Codex, Gemini or Antigravity. It runs in the background; click it to keep chatting. |
| 🎨 **12 themes, fully editable.** Six dark, six light — each a JSON file with more than 150 options for colours, sizes, spacing, fonts and translucency. | 🛡️ **Built to survive.** A watchdog restarts the desktop if it crashes and falls back to Explorer. Installers can't kill it. If all else fails, one Task Manager command brings Explorer back. |
| 🌍 **Eleven languages.** Velora starts in the language of your Windows, and one option changes it in every application. [See them all](#languages). | 🧩 **Its own applications.** Files, Terminal, Monitor, Capture, Preview, Notes, Calculator, Camera and a Store, all with the same look. |

## Install

1. Download **[`VeloraSetup.exe`](https://github.com/remdph/velora-desktop/releases/latest/download/VeloraSetup.exe)**. It is about a megabyte, and always brings the latest version.
2. Run it. A small progress bar appears; when it finishes, Velora is already your desktop. **No administrator is required.**

To install without a connection, take `Velora-<version>-setup.exe` from the [releases](https://github.com/remdph/velora-desktop/releases): it has everything inside.

Velora installs into your own user folder (`%LOCALAPPDATA%\Programs\Velora`). It needs **Windows 11**, or **Windows 10 version 2004 or newer** (tested on 22H2).

> [!IMPORTANT]
> **Windows does not know Velora yet.** Two things follow from that:
> - **SmartScreen** may show *"Windows protected your PC"* when you run the installer. Click **More info → Run anyway**. This is expected for a new program. `VeloraSetup.exe` is the same file in every version, so the warning should go away as more people use it.
> - **Windows Security (Defender)** can mistake a new program that becomes your shell for a threat. The installer does not touch any security setting. If something gets quarantined, you can review it and restore it in *Windows Security → Virus & threat protection → Protection history*.
>
> GitHub shows the SHA-256 of every file next to it. You can also [build it yourself](#build-from-source) from this source.

**The first time Velora starts**, it shows its [terms of use](TERMS.md): it comes as it is, without any warranty. Until you accept them nothing changes, and Windows keeps its own desktop. Then a short welcome walks you through choosing a theme and learning the desktop:

<div align="center">

![The four-page welcome tour, starting with the theme picker](docs/images/intro.webp)

</div>

**Updating** — Velora [does it on its own](#automatic-updates). You can also run `VeloraSetup.exe` again, even while Velora is running: it downloads only what changed, and repairs what is missing. **Uninstalling** — Windows Settings → *Installed apps*, or Control Panel → *Programs and Features*. Your configuration and themes are kept.

## The applications

Each component is a standalone executable in its own folder. They all live in the same directory and find each other there.

| Application | Executable | What it does | Status |
| --- | --- | --- | --- |
| [**Desktop**](velora-desktop/) | `velora-desktop.exe` | Wallpaper, icons, the top status bar, and the switch between Velora and Explorer | ✅ Ready |
| [**Dock**](velora-dock/) | `velora-dock.exe` | Application dock with live window previews, floating or as wide as the screen | ✅ Ready |
| [**Files**](velora-files/) | `velora-files.exe` | Tabbed file manager with your native right-click menu | ✅ Ready |
| [**Settings**](velora-settings/) | `velora-settings.exe` | Velora's options **and** a native Windows Settings built on the Win32 APIs | ✅ Ready |
| [**Search**](velora-search/) | `velora-search.exe` | Files + apps search, the launcher, and the way into the AI agents | ✅ Ready |
| [**Terminal**](velora-terminal/) | `velora-terminal.exe` | A modern terminal: PowerShell underneath, a Linux look on top | ✅ Ready |
| [**Monitor**](velora-monitor/) | `velora-monitor.exe` | CPU, GPU, memory, disk, temperatures and processes | ✅ Ready |
| [**Capture**](velora-capture/) | `velora-capture.exe` | Flameshot-style screenshots to annotate, plus MP4 video | ✅ Ready |
| [**Spaces**](velora-spaces/) | `velora-spaces.exe` | Virtual desktops, an overview of everything open, stage mode and window tiling | ✅ Ready |
| [**Preview**](velora-preview/) | `velora-preview.exe` | PDFs and images — view, annotate, sign; Quick Look with the spacebar | ✅ Ready |
| [**Notes**](velora-notes/) | `velora-notes.exe` | Notes with folders, tags, checklists, tables, pictures and a password | ✅ Ready |
| [**Calculator**](velora-calculator/) | `velora-calculator.exe` | Standard, scientific, programmer, graphs, dates, currencies and units | ✅ Ready |
| [**Camera**](velora-camera/) | `velora-camera.exe` | Photos, videos and QR codes | ✅ Ready |
| [**Store**](velora-store/) | `velora-store.exe` | Find, install and update the apps of the Microsoft Store, without Explorer | ✅ Ready |
| [**Intelligence**](velora-intelligence/) | `velora-intelligence.exe` | AI agents running in the background | ✅ Ready |
| [**Control**](velora-control/) | `velora-control.exe` | Control centre | 🔜 Planned |
| [**Flow**](velora-flow/) | `velora-flow.exe` | Desktop automation | 🔜 Planned |

[`velora-keyboard`](velora-keyboard/) holds the keyboard shortcuts and layouts (it listens in its own process, `velora-keys.exe`). [`velora-launcher`](velora-launcher/) is the small program that people download, and [`velora-setup`](velora-setup/) the installer that it opens. [`velora-core`](velora-core/) is the shared library every component is built on — themes, config, Direct2D rendering, the acrylic material, menus and inter-process messaging.

### Everyday shortcuts

| Action | How |
| --- | --- |
| Switch between Velora and Explorer | `Ctrl+Alt+Shift+V`, right-click the desktop, or Settings → System |
| Return to Velora from Explorer | The Velora icon in the system tray |
| Search | `Win+Space` |
| Launcher (all apps) | The `Windows` key, or its Dock icon |
| System menu | Click the logo (optionally bound to the `Windows` key) |
| Run / Files / Terminal | `Win+R` / `Win+E` / `Ctrl+Alt+T` |
| Capture a region / the whole screen | `Win+Shift+S` or `PrintScreen` / `Win+PrintScreen` |
| Record the screen / stop | `Win+Shift+R` / again, or its bar indicator |
| Switch apps / windows of one app, or of the set in stage mode | `Alt+Tab` / `Alt` + the key above `Tab` |

**Every one of these can be changed**, and so can those of each application: *Settings → Keyboard shortcuts*. Click on one and press the new keys.

With several monitors, `Alt+Tab` is seen on all of them, or only on the one where the pointer is: *Settings → System*.

The system menu mirrors the macOS Apple menu: *About This PC, System Settings, Store, Recent Items, Force Quit, Sleep, Restart, Shut Down, Lock Screen, Log Out*.

### Files, with your own right-click menu

Tabs, thumbnails, list and icon views, search as you type, and the spacebar for Quick Look. Everything is in a single line: the arrows, a short path that turns into a box when you click on it, the actions and the search. Drag a folder between two others in the sidebar to pin it there, or use *Pin to the sidebar* in its menu. The right-click menu is drawn by Velora but filled by Windows: the entries your programs add are there too, in the same style as the rest of the desktop.

<div align="center">

![The right-click menu in Velora Files, with the entries of the installed programs](docs/images/context-menu.webp)

</div>

## Search & AI

`Win+Space` opens a Spotlight-style box that searches apps, files and settings at once: type *dock size* or *resolution* and it opens Settings right there. It also does maths (`15% of 85`), converts units (`5 miles in km`), and offers to search the web or hand the task to an AI agent. The launcher view (`Windows` key) follows macOS: suggested apps on top, categories, and type-to-filter. Velora's own apps get their own first category.

<div align="center">

![The launcher with Velora's apps, and Spotlight-style search](docs/images/launcher.webp)
![Searching files and apps at once](docs/images/search.webp)

</div>

**AI mode** (`Tab` in search) hands your question or task to the first installed agent it finds — **Claude Code, Codex, Gemini CLI or Antigravity (`agy`)** — and runs it in the background. The answer appears right in the search box; running tasks sit below it with their status. Click one to open its conversation, read it, or give more instructions. Closing search doesn't stop the agent. In **Settings → Intelligence** you choose the agent, account, model, effort, working folder and permissions — by default it can do anything that doesn't need an administrator, and only asks for elevation.

## Terminal

A minimalist terminal with no menus and no status bar: **PowerShell underneath, a Linux look on top.** The prompt shows `user@host:~$` with the git branch; `ls`, `grep`, `sed`, `nano`, `vim` and friends work, and `apt` maps to winget. It opens WSL, Git Bash and cmd too. You can start typing the moment the window opens, and `Tab` completes the suggestion from your history. Pasting a picture writes the path of a temporary copy, so Claude Code and others attach it. Transparency, tabs, split panes, search, clickable links, and a command palette (`Ctrl+Shift+P`) with twelve live-preview colour schemes.

<div align="center">

![Velora Terminal with split panes and the Linux-style prompt](docs/images/terminal.webp)

</div>

| Action | Shortcut |
| --- | --- |
| Command palette | `Ctrl+Shift+P` |
| New tab / next tab | `Ctrl+Shift+T` / `Ctrl+Tab` |
| Split right / down / close pane | `Ctrl+Shift+D` / `Ctrl+Shift+E` / `Ctrl+Shift+W` |
| Find / clear | `Ctrl+Shift+F` / `Ctrl+Shift+K` |
| Previous / next command | `Ctrl+↑` / `Ctrl+↓` |

A dot beside each command shows whether it succeeded. With macOS shortcuts, `Cmd` replaces `Ctrl+Shift` and `Ctrl` is left free for the shell.

## Spaces & windows

Velora brings its own **virtual desktops and Mission Control** — Windows' own belong to Explorer. Open the overview on all your monitors at once, create and remove spaces, and **drag a window onto a small desktop**: it shrinks and glides into place, exactly like macOS. The whole desktop — wallpaper, icons and windows — slides as one when you switch.

| Action | Windows shortcuts | macOS shortcuts |
| --- | --- | --- |
| Overview of all windows & desktops | `Win+Tab` | `Ctrl+↑` |
| Move to the next / previous space | `Ctrl+Win+←/→` | `Cmd+Shift+←/→`, or `Ctrl+←/→` |
| Jump to one of the first six | `Ctrl+Win+1…6` | `Cmd+1…6` |
| Send the window to the next space | `Ctrl+Win+Alt+←/→`, or hold it at the edge | hold it at the edge |
| Tile to half / quarter / fill | `Ctrl+Alt+←→` / `+↑↓` / `+Enter` | `Ctrl+Option+…` |

Drag a window to a side (half), a corner (quarter), the bottom (a third) or the very top (full screen); near the top centre, seven layouts appear to choose from. **Clicking a Dock icon brings its window to the front, or shows a thumbnail of each one if the app has several.**

<div align="center">

![The thumbnails of the windows of an app, over its Dock icon](docs/images/dock-peek.webp)

</div>

With several monitors, the Dock goes to the one where the pointer is, and the overview is on all of them.

A thin transparent strip in the corner of the screen hides every window to show the desktop, and brings them back.

### Stage mode

One app in the middle, and the others at the left as small live windows, like the Stage Manager of macOS. **Click one to swap it in; drag it to the middle, or `Shift`+click it, to use both together**; from then on they come and go as one. **Drag a window to the side and it shrinks into one of them**: leave it between two, or on one to put both together. Click the wallpaper to see the desktop: its icons slide in from their side of the screen, and out again when a window comes back.

A maximized window takes the whole screen, and the others hide. Move the mouse to the left edge to see them: the window shrinks to make room, and stretches again when the mouse leaves.

Turn it on with its icon in the status bar, in *Settings → Desktops and windows*, or with the keys you choose for it.

## Keyboard

The language chip in the bar switches input language and layout. **Settings → Keyboard** has two independent choices:

- **System shortcuts** — Windows, macOS, or follow the keyboard. Applies to every keyboard.
- **Each connected keyboard** — Velora detects Apple vs. Windows (you can correct it), lets you choose what the keys next to the space bar do, and sets its physical layout automatically. On a **Windows keyboard with macOS shortcuts**, the keys take a Mac's positions: `Alt` becomes `Cmd` on both sides of the space bar, and `Windows` becomes `Option` (which types what `AltGr` used to).

These are the ones it comes with. You can choose others in *Settings → Keyboard shortcuts*.

| With macOS shortcuts | |
| --- | --- |
| Copy, paste, undo… | `Cmd+C`, `Cmd+V`, `Cmd+Z` |
| Switch app / window | `Cmd+Tab` / `Cmd`+the key above `Tab` |
| Search / launcher | `Cmd+Space` / `Cmd` alone |
| Close, minimise, hide, hide others | `Cmd+Q`, `Cmd+M`, `Cmd+H`, `Cmd+Opt+H` |
| Show desktop / hide the Dock | `Cmd+F3` / `Cmd+Opt+D` |
| Screenshots / screen recording | `Cmd+Shift+3/4` / `Cmd+Shift+5` |
| Resource Monitor / Lock | `Cmd+Opt+Esc` / `Ctrl+Cmd+Q` |
| Suspend / resume all key handling | `Ctrl+Opt+Cmd+P` |

## Capture

Screenshots with the toolset of Flameshot — pen, arrows, shapes, text, numbered steps, highlighter, pixelate — plus **screen recording to MP4** (region, window or full screen; system and microphone audio; pause). Compression is done on your GPU (H.264 or H.265) with a quality you pick, and ffmpeg is bundled. `Enter` copies and saves; you can also pin the shot on top or open it elsewhere.

<div align="center">

![Annotating a screenshot with the Capture toolbar](docs/images/capture.webp)

</div>

## Monitor

A live view of CPU, GPU, memory, disk and network with graphs and temperatures, and one page per resource. The process list shows **your** processes, grouped by app; *All* adds the system's. Sort by any column, search as you type, and close a process with the row's `×` (polite) or `Del` (forced, with confirmation). The CPU temperature needs HWiNFO or Core Temp open, because Windows doesn't expose it otherwise.

## Preview

PDFs and images that open the way macOS Preview does: thumbnails, outline, search, loupe, and annotation — highlight, draw, add text and shapes, and **sign a PDF**. Insert, rotate, extract and reorder pages. Quick Look any file by selecting it and pressing the spacebar.

<div align="center">

![Preview showing a PDF with its page thumbnails](docs/images/preview.webp)

</div>

## Notes

Works like Notes on a Mac, in a Windows window: folders, tags, a list or a gallery, and one page per note. The first line is the title and everything is saved as you write. It has titles, lists, **checklists**, tables, quotes, a highlighter, pictures and files, links between notes (`>>`), find and replace, and it works out what you write before an equals sign. Pin a note, **lock it with a password**, or export it as PDF, Markdown, HTML or text. Deleted notes wait for 30 days.

Each note is a file on your computer. Put the folder in OneDrive (*Settings → Notes*) to have them on others.

## Calculator & Camera

Those of Windows need Explorer. These don't, and whatever asks for those opens these.

**Calculator** has the standard, scientific and programmer modes with their memory and history, graphs of functions, the days between two dates, 12 kinds of units and 61 currencies.

**Camera** takes photos and records video with any camera that Windows knows: timer, zoom, guide lines, several cameras and qualities, and the brightness, focus or exposure that each one lets you change. It reads QR codes, and turns the camera off when you minimise it.

## Store

The Microsoft Store app needs Explorer, so Velora has its own window on it: rankings and categories, search, product pages with screenshots, one-click install of free apps, and an *Updates* page for every Store app on the computer. It talks to the command-line tool that comes with the Microsoft Store of Windows, so everything comes from Microsoft, with your account. Paid apps are bought on the Store's web site.

Links to the Store (`ms-windows-store:`) opened from Velora go there too.

## Status bar panels

Click any bar icon for a panel — no Windows applets involved:

- **Sound** — output and input device, per-app volume, balance, live level, mic test.
- **Network** — Wi-Fi connect/forget, adapter details, static or automatic IP & DNS, VPNs.
- **Bluetooth** — toggle, connected devices and their battery, pair and remove.
- **Battery** — charge, time left, draw, screen brightness and power mode.
- **Clock** — an analog clock, a calendar you can page through, and a world clock, with the latest **system notifications** and a *Clear all* below.

**Notifications** appear at the top right for a moment, over the other windows, and stay in the clock panel. The bell in that panel turns on *Do not disturb*, and right-clicking a notification silences one program or everything for an hour. They also stay quiet while something fills the screen or is being recorded. A crossed bell in the bar shows that they are off, and a dot on the clock that there is something you haven't seen.

When there is a **new version of Velora**, a coloured arrow appears next to the clock and takes you to the update.

<div align="center">

![The clock panel with calendar and notifications](docs/images/clock.webp)
![The network panel](docs/images/panel-network.webp)

</div>

What a program opens from its tray icon goes right below it, even if the program expects a taskbar at the bottom. The small arrow at the left of the icons collapses them, and remembers its state.

## Settings

Velora's options **and** a full Windows settings, rebuilt by Velora on the Win32 APIs because the real Settings app needs Explorer: Windows Update, display, sound, network, Bluetooth, power, storage, date & region, apps, accounts, privacy & security, accessibility, and an *Advanced* page that opens the classic Windows dialogs. Anything that needs an administrator runs in a small separate helper.

The pages about how Velora looks open in **Simple** mode: *Size of the Dock*, *Transparency*, *Corners* or *Size of everything* are one slider each, and move every option behind them. **Advanced** has all of the options, one by one. Both change the same things, so you can go from one to the other at any time.

<div align="center">

![The themes page in Velora Settings](docs/images/settings-themes.webp)

</div>

## Languages

**English · Español · Français · Italiano · Deutsch · Português · 日本語 · 简体中文 · 繁體中文 · 한국어 · Русский**

Velora takes the language of Windows, and *Settings → System* changes it for every application. Most of the translations have not been read by a native speaker yet: each language is one text file, and [anyone can correct it](docs/languages.md).

## Themes

Twelve themes ship in the box — **six dark** (Velora Dark, Northern Tide, Reef, Sunset, Graphite, Cocoa) and **six light** (Velora Light, Caribbean, Sand, Coral, Lavender, Mint). Choosing one also switches Windows to light or dark, so the apps that follow Windows come along. With *"Same as Windows"*, Velora follows Windows instead.

<div align="center">

![The twelve built-in themes](docs/images/themes.webp)

</div>

Themes are JSON files with more than 150 options — colours, icon sizes, spacing, fonts, translucency, corner radii. Create your own in Settings or any text editor; Velora applies your edits the moment you save. See the [**theme guide**](docs/themes.md). Four wallpapers are included (Caribbean Wave, Reef, Sunset, Northern Tide), and you can add your own. Programs with animated wallpapers, such as Wallpaper Engine, find room under the icons.

## Build from source

Requires stable Rust (`x86_64-pc-windows-msvc`) and the Visual Studio Build Tools with the Windows SDK.

```powershell
cargo build --release
```

If Velora is running, use `.\update.ps1` — Windows won't overwrite a program in use, so the script moves it aside first. To build the installer, use `.\installer.ps1` ([details](velora-setup/)). The executables land in `target\release` and must stay together.

To run without installing:

```powershell
.\target\release\velora-desktop.exe
```

| Flag | Effect |
| --- | --- |
| `--explorer` | Restore Explorer and put Velora on standby (also a rescue if no desktop is up) |
| `--velora`, `--toggle` | Return to Velora, or toggle |
| `--quit` | Restore Explorer and close Velora |
| `--preview` | Show the desktop and bar in a window, without touching Explorer |

`--preview --theme=light` and `velora-dock.exe --theme=dark` show the other theme without changing Windows' setting.

## How the shell switch works

- On sign-in, Windows launches Velora instead of Explorer via your user's `Shell` registry value — **no administrator**. Velora also starts your startup programs (nobody else would, without Explorer) and respects the ones you disabled in Task Manager. Turn it off in Settings → System.
- If Velora can't start, or no desktop appears within 90 seconds, Explorer comes back and Windows boots with it next time.
- If an antivirus removes that registry value, Velora doesn't fight it — it starts *after* Explorer, as an ordinary startup program.
- Installers that ask to close programs can't close Velora.
- A second process (`--guard`) watches the desktop: if it exits unexpectedly it reopens it, and after repeated failures it restores Explorer.
- Last resort: `Ctrl+Shift+Esc` → *Run new task* → `explorer.exe`.

**Default file explorer** — when enabled (it is by default), programs that ask Windows to open a folder use Velora Files. It only writes to your user's registry and is undone in Settings → *Files and windows*, or with `velora-files.exe --unregister`. Turn it off before deleting or moving the executables.

## Known limitations

- Most Store apps (WhatsApp, Photos, Paint…) open without Explorer. The few pure-UWP ones can't — Velora says so and offers to switch to the Windows desktop. For Calculator, Camera, Settings and the Store it has its own.
- The Xbox app and its Game Bar need Explorer. When you press the Xbox button of a controller, Velora offers to switch to the Windows desktop and open Xbox there; Settings → System turns that off.
- On Windows 10, windows have a flat background and icons come from that system's icon font. Many of its Store apps are pure UWP and won't open without Explorer.
- Windows doesn't expose the CPU temperature; Monitor shows it when HWiNFO or Core Temp is open.
- The Start menu of Windows depends on Explorer. Notifications don't: Velora shows them itself, without the buttons some of them carry.
- Store needs a recent Microsoft Store in Windows (22611 or newer). If yours is older, it offers to update it with one click.
- With an **administrator program in the foreground**, Windows won't let Velora read or write keys. `Cmd+Tab` and `Cmd+Space` still work; for the rest (like `Cmd+V`), allow it in Settings → Keyboard (Windows asks once).
- With multiple monitors, all screens change desktop together.
- Programs that call `explorer.exe` directly (e.g. "Show in Explorer") still open the Windows Explorer; the desktop stays Velora's.

## Automatic updates

Velora checks its public GitHub Releases when it starts and every two hours. By default it installs a new version when nobody is using the computer; in Settings → Updates you can ask it to only notify, or not check at all. It downloads only the programs that change. **Only releases published on this GitHub repository are accepted**, and every file has to match the SHA-256 in the list of its release before it is used.

Publishing a release: change `release` in `Cargo.toml`, write `docs/releases/<version>.md`, build with `.\installer.ps1 -Public`, and create a GitHub release tagged `v<version>` with the four files it leaves in `dist\public\<version>`. Its notes become the "What's new" text. A program that has not changed since another release is published again exactly as it was ([how](velora-setup/#preparing-a-version)).

## Data & privacy

Configuration (`config.json`), themes, added wallpapers, icon positions, pinned apps and logs live in `%LOCALAPPDATA%\Velora`. Development builds use `%LOCALAPPDATA%\Velora Dev` so they never mix. 

**Velora has no account and does not follow what you do.** The only thing it can send to its authors is a report when something fails, and you decide how:

- **With the box about reports ticked**, next to the terms of use the first time it starts, a report is sent on its own when a program of Velora closes because of an error or stops answering.
- **Without it**, nothing is sent. Velora asks after each failure, and you can read the whole report before you press *Send the report*.

Change it at any time in *Settings → System*, where it can be turned off altogether. A report says what failed and where, the versions of Velora and Windows, the graphics card, the screens, the language and the last lines of its log, without names of files, of people or of the computer. It is used only to diagnose the failure, and deleted when it is no longer needed: within 90 days at most. There is a copy of each one in `%LOCALAPPDATA%\Velora\reports`. [More about them](https://velora-desktop.dev/privacy).

This is everything that uses the network:

- **Reports of failures** — go to `report.velora-desktop.dev`, only as said above.
- **Updates of Velora** — asks GitHub for the latest release and downloads what changed. You can turn it off in Settings → Updates.
- **Store** — while it is open, it asks the Microsoft Store through Microsoft's own tool, and brings logos and screenshots from Microsoft's servers.
- **Currencies** — the Calculator brings the exchange rates of the day when you open that page, from a [public list](https://github.com/fawazahmed0/exchange-api). It sends nothing about you or what you convert.
- **Windows Update** — when you use its page in Settings, through Windows' own service.
- **Web searches** — only when you choose one; they open in your browser.
- **AI agents** — only when you hand them a task. Claude Code, Codex, Gemini or Antigravity send it to their own provider, under your account and their terms.
- **`apt` in the terminal** — runs winget, like any other program you start there.

## License & third-party software

Velora is free software under the [**GNU General Public License v3.0**](LICENSE) or later, and comes **without any warranty**: see the [terms of use](TERMS.md). What comes with it keeps its own license, and every text is installed next to the programs (*Settings → About → Licences*):

- **FFmpeg** with x264 and x265 (recording) — GPL. A separate program, built without changes: [sources and license](velora-capture/ffmpeg/velora-ffmpeg-license.txt), [build script](velora-capture/ffmpeg/build.sh).
- **PDFium** (PDF rendering) — [BSD-3-Clause and others](velora-preview/pdfium/velora-pdfium-license.txt).
- **Rust libraries** — MIT, Apache-2.0 and similar: [the full list with every notice](velora-core/licenses/velora-libraries-license.txt).

The wallpapers were made for Velora by its author.

Velora is an independent project. It is not affiliated with, endorsed by or sponsored by Microsoft or Apple. Windows, Microsoft Store and Explorer are trademarks of the Microsoft group of companies; macOS, Mac, Spotlight and Mission Control are trademarks of Apple Inc. All other names belong to their owners and are only used to describe what Velora does.

---

<div align="center">

Made with Rust and a lot of Direct2D. **[Download the latest release →](https://github.com/remdph/velora-desktop/releases)** · **[velora-desktop.dev](https://velora-desktop.dev)**

Made with ❤️ by a Mac user who works on Windows.

</div>
