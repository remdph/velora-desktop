# Changelog

What changes in each version of Velora Desktop. The newest one is first.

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
