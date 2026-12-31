# Changelog

What changes in each version of Velora Desktop. The newest one is first.

## 0.7.1 — 2026-12-31

The last version of Velora Desktop. The project is called **RustWin** now, and it goes on in [its own repository](https://github.com/remdph/rustwin).

### Changed

- **Updating to this version installs RustWin,** with your settings, themes and notes, and takes the programs of Velora away. Nothing of Velora is touched until RustWin is in its place.

## 0.7.0 — 2026-12-31

### Added

- **Velora speaks eleven languages:** English, Spanish, French, Italian, German, Portuguese, Japanese, Chinese (simplified and traditional), Korean and Russian. It takes that of Windows, and *Settings → System → Language of Velora* changes every application at once. Dates, amounts and the search in Settings follow it too. [How to correct a translation](docs/languages.md).
- **Writing in Japanese, Chinese or Korean:** the characters to choose from appear next to the text cursor.
- **Terms of use,** the first time that Velora starts. Until they are accepted nothing changes, and Windows keeps its own desktop.
- **Reports of failures can be sent.** A box next to the terms of use decides it: with it, a report leaves on its own when a program fails; without it, Velora asks each time, and shows all of it first. They serve only to diagnose the failure, and they are deleted within 90 days. *Settings → System* changes it. [What they say](https://velora-desktop.dev/privacy).
- **A site of its own:** [velora-desktop.dev](https://velora-desktop.dev).

### Changed

- **Stage mode, closing what is in the middle** goes back to what you were using before, instead of leaving the desktop there.
- **Settings** gives each label all the room there is, instead of cutting it short.

### Fixed

- **Stage mode took a whole processor all the time,** since 0.6.3, and many times nothing that had to happen later did: windows that open did not join the sets, the miniatures stayed over a maximized window, or did not come when the mouse reached the edge.
- **Windows 10, maximized windows** take the room there is for them when it changes. Those that were open when Velora began stayed under the bar, with a gap below, and one that had the whole screen was taken for a game: the Dock did not come.
- **Ending a program of Velora from PowerShell** is not taken for a failure any more.
- **Stage mode, a window that something else moves** while it waits at the side is no longer seen twice.
- **Stage mode, a window that takes a while to open** is noticed as soon as it is ready. On slow computers, or with programs that name their window late, it stayed on the screen without being one of the sets, and going to it with `Alt+Tab` played the movement behind it.

## 0.6.4 — 2026-12-30

### Changed

- **Stage mode, a window taken to another space in the overview** is the one in the middle there, whether the space is new or not. The one that was there goes to the side. Until now it was the one that arrived that waited at the side.
- **Stage mode, `Alt` or `Cmd` and the key above `Tab`** go through the windows of the set in the middle, whatever application each one is of. Holding the key shows those. Without stage mode it is as before: the windows of the application in use.

### Fixed

- **Notes, the buttons to minimize, maximize and close** are seen again with the dark and the light themes. The sheet of the note covered them. They are now as tall as the bar, like those of Files and Terminal.
- **Stage mode, maximized Chromium programs:** Chrome, Edge, VS Code and others made with the same engine now stay narrow while the applications at the side are on screen. They used to fill the screen again as soon as the movement ended, with the miniatures over them.
- **Taking a maximized window to the side** no longer brings it back with a wrong size.
- **Maximizing a window that is giving room to the side** leaves it maximized when the side goes. It could get back its size of before.
- **A window dragged to the side and back** is left closer to where the mouse has it.

## 0.6.3 — 2026-12-30

### Added

- **Stage mode, taking a window to the side:** the window gets smaller as it goes, until it is one of the miniatures. Leave it between two of them, which open a gap for it, or on one of them, to put both together. If you take it back to the middle, it grows again; with `Esc` it goes back to where it was.

### Changed

- **Everything follows the mouse more closely:** scrolling, dragging and every other movement are seen 50 thousandths of a second earlier. Each frame now waits for the one before to be on screen, instead of being drawn long before. A slower computer keeps its smoothness: Velora notices, and draws one frame ahead.
- **Stage mode with two monitors:** when there is another one at the left, the applications at the side come out as the mouse gets near the edge, since it does not stop there. How near can be chosen in Settings › Desktops and windows.
- **Resizing a window** of Velora keeps up with the mouse.
- **Files** draws long lists with a third of the work, because it keeps the names it has already laid out.
- **The Dock in stage mode:** clicking the icon of the window in use takes it to the side with the others, instead of minimizing it.
- **The icons of the desktop** also fade while they slide away in stage mode.

### Fixed

- **A window that goes to the side** arrives with the tilt, the size and the shadow that it will have there, also with the mouse over its place, and leaves from how it is seen. It used to be corrected at the end. The icon of its application comes with it, little by little.
- **The whole screen** got darker for an instant at the end of each movement of windows.
- **A maximized window that makes room for the applications at the side** no longer jumps at the end of its movement, nor when it stretches again. It happened with those that draw their own frame, such as Files, browsers and many editors.
- **The shadow of the window in use** no longer gets lighter as soon as something moves. Each window keeps the one it has, and it changes little by little only when another one is the one in use. On Windows 11.
- **Menus of the icons in the status bar:** those of some programs opened in the corner of the screen or stayed behind the bar. They now always open right below their icon, and programs that ask where the taskbar is get an answer.

## 0.6.2 — 2026-12-30

### Changed

- **Stage mode leaves the whole screen to a maximized window:** the applications that wait at the side hide, and the window takes their place. With the mouse at the left edge they come back and the window shrinks to make room for them; when the mouse leaves, they go and it stretches again. The same goes for any window that reaches the side. It can be turned off in Settings › Desktops and windows, and then windows always leave them room, as before.
- **The icons of the desktop** go out by their side of the screen when a window comes to the middle in stage mode, and come back from there, instead of fading. It is the right or the left, wherever they are aligned.
- **Taking a window to the side** also works while the applications that wait there are hidden: they come out when it gets near.

## 0.6.1 — 2026-12-30

### Fixed

- **Overview from stage mode:** the windows that wait at the side are sharp all the way to their place, and not only when they arrive.

## 0.6.0 — 2026-12-30

### Added

- **Dock on every monitor:** with more than one, it goes to the one where the pointer is. *Settings → Dock* can leave it always on the main one, as it was until now.
- **Stage mode**, as the Stage Manager of macOS: one application in the middle, and the others at the left as small live windows. A click on one swaps it for the one in the middle. To use some together, drag one to the middle, or click it with `Shift`; from then on they come and go as one. Dragging a window to the side takes it out. A click on the wallpaper puts everything aside and shows the desktop, whose icons are hidden meanwhile. Each monitor and each desktop has its own. It is turned on and off with its icon in the status bar, in *Settings → Desktops and windows*, or with the keys you choose for it.
- **Dock and launcher:** the Dock is on screen while the launcher is, even if it is set to hide.

### Changed

- With the Dock always in sight, maximized windows leave room for it on every monitor, and not only on the main one.
- **Files, simpler:** the arrows, the path, the actions and the search box are now in a single line. The path is short, with the folder and the one it is in; a click turns it into a box with all of it, and the three dots have the folders above. The actions are symbols that say what they are for, with their keys, when the mouse rests on them. In a narrow window the search box becomes a symbol, and the actions that need a selection go into the menu of the three dots.
- **Tabs of Files:** they touch the top of the window, the button for a new one is smaller, and the buttons to minimize, maximize and close fill the whole height.
- **Tabs of the Terminal:** the same as those of Files. The one in use is joined to the text below it, and has its button to close it always in sight.
- **Overview:** the pictures of the desktops have square corners.
- **Clean miniatures everywhere:** in the overview, on the desktops at the top of it, in stage mode, in the Dock and in `Alt+Tab`. Thin lines and small letters no longer come out in pieces, the corners have a smooth curve, and it stays so while they move.

### Fixed

- **Terminal:** it closed by itself with many tabs in a narrow window. Now they become narrower, as many as there are.
- **Terminal in full screen:** the button to maximize takes the window back to how it was.

## 0.5.0 — 2026-12-29

### Added

- **`VeloraSetup.exe`:** a small program of about a megabyte that downloads the last version and installs it. It is the same file in every version, so that Windows can get to know it. If something is missing or damaged, running it again puts it right. The complete installer is still there, to install without a connection.

- **Overview on every monitor:** each one has its own row of spaces at the top, with the windows that are on it. Until now only the main one did, and the others only showed their windows.
- **Overview and Dock:** the Dock is on screen while the overview is, even if it is set to hide. Choosing an application in it closes the overview and goes to its window, in whatever space it is.
- **Keyboard shortcuts of your own:** *Settings → Keyboard shortcuts* has all of them, 294 in 17 groups: those that work everywhere, those of windows, desktops and captures, those of macOS, and those of each application. Click on one and press the new keys. It can have more than one, or none, and it tells when some keys already belong to something else. Menus show the keys there are now.
- **Things that had no keys and can have them now:** open the monitor or Settings, all the applications, show the desktop, minimize, hide or close the application, copy the screen or a part of it, and some of the terminal.
- **Alt+Tab on every monitor:** the switcher is seen on all of them at once. *Settings → System* can leave it only on the one where the pointer is, whatever window is in use. Until now it was on the monitor of that window.

### Changed

- **Dock:** a click opens the application, or brings its window to the front if it has one. With more than one, the click shows a picture of each to choose from, and another click puts them away. Resting the mouse on an icon only shows its name. *Settings → Dock* still has the way it was before.
- **Updates download only the programs that change**, instead of everything. If the connection breaks, they go on from where they were.
- The version of Velora is no longer inside each program, but in a list next to them. The one in the properties of a file is the version in which it last changed.
- A copy of Velora made from its source no longer looks for new versions, which would have taken its place.

## 0.4.0 — 2026-12-29

### Added

- **Settings, simple mode:** the pages about themes, colours, the bar, the Dock, the desktop, windows, Files, search and the terminal have a few settings that change many options at once, such as *Size of the Dock*, *Transparency*, *Corners* or *Size of everything*. In the middle, each one is as the theme has it. Every option is still there, in the advanced mode, with a switch at the top of the page.
- **Search finds settings:** pages, sections and options of Velora and of Windows. Choosing one opens Settings right there and makes it stand out for a moment.
- **Reports of failures:** when a program of Velora closes because of an error or stops answering, it prepares a report without personal data and asks whether to send it. There is nowhere to send them yet: they stay in the computer. *Settings → System → If something fails*.
- **Terminal:** pasting a picture saves it as a temporary file and writes its path, which programs such as Claude Code take as an attachment. Files that were copied can be pasted too.

### Changed

- **Search and applications:** those of the Microsoft Store that cannot open without Explorer, such as the Calculator of Windows, Xbox or Media Player, are not shown while Velora is the desktop.

## 0.3.3 — 2026-12-29

### Fixed

- **Settings:** the lists of options ignored the mouse until the second click, and only the keyboard could choose. The window kept the mouse for itself while the list was open. The same went for the menu of a theme and for the questions that Settings asks.
- **Opening videos, music, photos and texts:** when their usual program came from the Microsoft Store, as in most Windows 11, double-clicking them hung for most of a minute and could end in an error. The programs that work without Explorer now open at once. Media Player does not, so videos and music play in the window of Quick Look, with a button to open them in another player.

## 0.3.2 — 2026-12-28

### Fixed

- **Games without borders:** the bar and the Dock could stay in front of a game that fills the screen, when the game was in sight but was not the window in use: while it loads, or while working in another monitor. Now they look at what fills each monitor.

## 0.3.1 — 2026-12-28

### Added

- **Animated wallpapers:** Wallpaper Engine, and other programs that put their own window behind the icons, now find the desktop they expect. What is configured in them is what is seen: Velora only makes room.

### Fixed

- **Dock:** all its icons vanished for a moment when another program told Windows that a setting had changed, even one that has nothing to do with the Dock. On a computer where that happens often, it blinked again and again.

### Changed

- **Dock:** it writes in `dock.log`, in `%LOCALAPPDATA%\Velora`, what may explain that it blinks: the graphics card, the size of the screen, and each change that Windows announces.

## 0.3.0 — 2026-12-28

### Added

- **Notes:** a new application that works like the one of a Mac. Folders, tags, checklists, tables, pictures and files, links between notes, find and replace, notes with a password, sums that work themselves out, and export to PDF, Markdown, HTML and text.
- **Calculator:** standard, scientific and programmer, with memory and history, graphs, dates, currencies and 12 kinds of units. The calculator key, `calc` and the links to the one of Windows open it.
- **Camera:** photos, videos and QR codes, with timer, zoom, guide lines and the adjustments of each camera.
- **Dock:** it can be as wide as the screen, with its icons at the left, in the centre or at the right. *Settings → Dock*.
- **Controllers:** the Xbox button offers to switch to the Windows desktop and open Xbox there. Neither the Xbox app nor the Game Bar works without Explorer.

### Changed

- **Menus:** a very long one takes up to 70 % of the height of the screen and scrolls, with a thin bar at its side that can be dragged.

### Fixed

- **Desktop:** clicking on it made the pointer stutter for a moment. It was drawn again whole, and as a game draws; now it is a still picture where only what changes is painted.
- **Desktop and Files:** *Set as desktop background*, in the menu of a picture, did nothing.
- **Xbox app:** opening it did nothing. Velora now says that it needs the Windows desktop.
- **Settings → Updates:** an update that had just been installed was offered again until the window was closed.

## 0.2.1 — 2026-12-28

There is no 0.2.0: what was going to be in it is here.

### Added

- **Store:** a new application to find, install and update the apps of the Microsoft Store, whose own window only works with Explorer. It has rankings, categories, search, product pages with screenshots and an *Updates* page. The system menu and the links to the store open it. If the Microsoft Store of Windows is too old for it, it offers to update it.
- **Notifications:** what programs tell appears at the top right, over the other windows, for as long as Windows is set to show notifications. A click opens the program, and it stays in the panel of the clock. A dot on the clock says that there is something new.
- **Do not disturb:** the bell in the panel of the clock, or the right-click menu of a notification, silences everything, everything for an hour, or one program. *Settings → Notifications* has the rest. Nothing appears while something fills the screen or is being recorded, unless you change it.
- **Status bar:** when there is a new version of Velora, a coloured arrow beside the clock leads to the page that updates it.

### Changed

- **Spaces:** in the overview, a new desktop grows from the button that adds it while the others make room. When a window is dropped on that button, its desktop opens around it.
- **Spaces:** the line around the chosen window in the overview is thin, follows the corners of the window and has the same thickness on every side.
- **Terminal:** the cursor goes to another line at once. Along the same line it still glides.
- **Updates:** Velora looks for new versions shortly after starting and every two hours. If Settings finds one first, the bar shows it at once.

### Fixed

- **Search, launcher, Dock and menus:** the icons of Velora's own applications could be missing, or be a blank sheet, if they were asked for while Velora was being updated. They are now read from the programs themselves, and an icon that fails is asked for again.
- **Status bar:** it was not painted while the panel of the clock was open, so the time stood still.

## 0.1.2 — 2026-12-28

### Fixed

- **Search and launcher:** programs that have just been installed appear within a few seconds, and those that are removed go away. Windows only updates its own list while Explorer runs, so Velora now also reads the Start menu, and Windows tells it when something changes: nothing is checked in the meantime.
- **Menus, panels and dialogs:** their shadow fades together with them. On Windows 10, and with themes that have their own corner radius, the outline stayed behind for a moment.
- **Settings:** after an update, a window of the previous version stayed open and went on offering the version that was already installed. The installer now opens the new one in its place.
- **Capture:** opened from the search, the launcher or a menu, it waits until they are gone before it freezes the screen.
- **Search:** files that were deleted a moment ago are not offered any more.

### Changed

- **Settings → Updates:** Velora is at the top, before Windows.
- **Licences:** the text of the licence of Velora and the notices of the libraries it is made with are installed with it, and can be read in *Settings → About → Licences*.

## 0.1.1 — 2026-12-28

### Added

- **Files:** folders can be pinned to the sidebar, by dragging them between two others or from the right-click menu, and unpinned the same way. *Home* shows the same folders.
- **Terminal:** the prompt and the cursor are there as soon as the window opens, and you can already type while PowerShell starts.
- **Terminal:** `Tab` completes the suggestion from the history.

### Changed

- **Dock:** the previews of an app's windows appear at once, without waiting.
- **Spaces:** every window has the same shadow while desktops slide and in the overview.
- **Terminal:** the shell starts in the background, so a slow start no longer delays the window. If it cannot start, the reason is shown in the terminal.
- **Updates:** a build without a signature only accepts the exact file that GitHub reports for the release.

### Fixed

- **Spaces:** going to a desktop right after dropping a window into it left a picture in front of the real windows, which looked frozen until you left and came back.
- **Spaces:** the windows that stayed blinked for two frames after dropping another one into a different desktop. The same happened when closing a window or removing a desktop from the overview.

## 0.1.0 — 2026-12-28

First public release. See its [notes](docs/releases/0.1.0.md).
