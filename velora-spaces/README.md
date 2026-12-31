# Velora Spaces

Multiple desktops, an overview of everything that is open and places to arrange windows. Velora Desktop starts it, and it closes with it.

| File | What it does |
| --- | --- |
| `model.rs` | Which desktops exist and which windows each one has. Pure logic |
| `arrange.rs` | How to show many windows at once without covering any. Pure logic |
| `zones.rs` | The parts of the screen and how to move from one to another. Pure logic |
| `windows_now.rs` | The real windows: which ones there are and how to move them |
| `stage.rs` | What you see while windows move, and the overview |
| `sheet.rs` | The screen as a single sheet: desktop, shadows and windows, composited by the graphics card |
| `tiling.rs` | Dragging to the edges, the preview and the layouts |
| `scene.rs`, `side.rs` | Stage mode: which windows are used together, and the sets that wait at the side |
| `host/turns.rs`, `host/room.rs` | Stage mode: who goes to the middle, when the sides come and go, and the windows that give them room meanwhile |
| `hand.rs`, `host/hold.rs` | Stage mode: a window on its way to the side, which gets smaller under the mouse, and where it is left |
| `host.rs` | Ties it all together: keys, commands from other components and what windows do |

## How it works

- **Windows on other desktops wait off screen,** just below it, neither hidden nor minimized. That way they stay alive and can be shown in the overview.
- **Nothing is animated by moving real windows.** The screen is covered with a sheet identical to it, the windows move into place behind it and the sheet slides, with the wallpaper and icons. No program has to keep up. The bar and the Dock stay still.
- **The sheet is a DirectComposition tree.** The live images of the windows come from an undocumented DWM function (number 147 of `dwmapi.dll`), which allows other things to be placed between them. The only thing missing is the shadow: Velora draws it with the measurements of each Windows version's own (`velora-core/src/shadow.rs`). Where that function does not exist, normal thumbnails are used, without shadows.
- **Every monitor has its row of desktops in the overview,** drawn at its own scale and with the windows that are on it. The desktops are the same everywhere: going to another one changes all the monitors. A window dropped on the row of another monitor goes to that desktop, but stays on its monitor.
- **The Dock knows when the overview is there** (`ipc::overview_message`), to stay in front of it even if it hides or a game covers it. If a window comes to the front meanwhile, the overview closes towards the desktop where it is.
- **When it finishes, the sheet fades out** instead of being removed at once, in case something is not exactly the same.
- **The state is saved in `spaces.json`** every time something changes. If the process crashes, the next one finds the windows. If all of Velora crashes, its watchdog runs `velora-spaces.exe --rescue` before opening Explorer.
- **Administrator windows** can only be moved if the keyboard layer for all programs is allowed (`velora-keyboard/src/everywhere.rs`), since that is what moves them. Otherwise, they appear on every desktop.

## Testing without moving anything

In a development build, the `Velora.Spaces.Debug` message with `wParam` 1 slides the sheet to a desktop that does not exist, and with 2 holds it still for 0.7 seconds, to compare it with the real screen. Windows are not touched in either case.
