# Velora Capture

Screenshots to crop and draw on, with the features of [Flameshot](https://flameshot.org), and screen recordings as MP4. It opens when needed. It then stays idle for five minutes, so that the next capture is immediate, and closes.

| File | What it does |
| --- | --- |
| `marks.rs` | What can be drawn: where it is and what is under the pointer. Pure logic |
| `draw.rs` | How it is painted, the same on screen as in the file |
| `editor.rs` | Choosing the area, the tools and the toolbars. It knows nothing about windows, so it can be tested without taking over the screen |
| `overlay.rs` | The editor window |
| `pin.rs` | Images pinned on top of everything |
| `notice.rs` | The card with the result |
| `live.rs` | Countdown, frame and controls while recording |
| `host.rs` | Ties it all together: commands, saving, copying and closing |
| `store.rs` | Names, folders, formats and other programs |
| `grab.rs` | The screen and the pointer as an image |
| `record/` | Recording: `image.rs` the frames, `sound.rs` the sound, `time.rs` the clock, `encoder.rs` ffmpeg |
| `ffmpeg/` | The ffmpeg that ships with Velora, its license and how it is built |

## While capturing

Dragging selects an area, a click selects a window and `Enter` the whole screen. Then:

| Action | Key |
| --- | --- |
| Pencil, line, arrow | `P`, `D`, `A` |
| Frame, filled rectangle, circle | `S`, `R`, `C` |
| Highlighter, text, numbers | `M`, `T`, `N` |
| Pixelate or blur, invert colors | `B`, `I` |
| Move the area or what has been drawn | `V`, or the current tool's key again |
| Straight or diagonal line, square, perfect circle | `Ctrl` while drawing |
| Thickness | Wheel |
| Colors | Right button; `G` picks one from the screen |
| Show or hide the tool options | `Space` |
| Move the area / resize it / from both sides | Arrows / with `Shift` / with `Ctrl+Shift` |
| Resize both sides at once with the mouse | `Shift` while dragging an edge |
| Copy and save | `Enter` or double click |
| Copy, save, save as | `Ctrl+C`, `Ctrl+S`, `Ctrl+Shift+S` |
| Pin on top of everything, open with another program | `Ctrl+P`, `Ctrl+O` |
| Undo, redo | `Ctrl+Z`, `Ctrl+Shift+Z` |
| Choose another area, exit | `Ctrl+Backspace`, `Esc` |

A pinned image can be dragged, is resized with the wheel and made transparent with `Ctrl` and the wheel. `R` rotates it, and `Esc` or a double click closes it.

The one thing missing from Flameshot is uploading the image to Imgur: it would publish the capture on a third-party service, and it needs a key for their API.

## While recording

- **Frames come from the graphics card** (Desktop Duplication), which also scales them down, paints the pointer and converts them to NV12. Only the result is brought down to memory. When that is not possible, as with a rotated monitor, the screen is copied with GDI, which is slower.
- **Sound is placed by the time it played,** not by the time it arrives, so that it does not drift from the picture. System sound and the microphone go into the same track.
- **A pause stops the clock** for both. If the computer misses a frame, the next one counts for it: the video always lasts as long as it should.
- **The control bar, the frame and the cards** do not appear in captures or videos. On Windows 10 they have no shadow, because there it is a separate window that cannot be left out.
- **The MP4 is written in fragments** (`hybrid_fragmented`), so it can be opened even if the computer shuts down halfway.

Quality is chosen in the toolbar or in Settings > Captures and videos. The result card lets you make a lighter copy afterwards.

| Quality | x264 CRF | Text at 4K, 4 s |
| --- | --- | --- |
| High | 17 | 3.3 MB |
| Balanced | 23 | 2.1 MB |
| Light | 28 | 1.4 MB |
| Minimum | 33 | 1.0 MB |

- **The graphics card compresses** if it can (NVIDIA, AMD or whatever Windows offers, in that order), and otherwise the processor does. Measured with an RTX 3090 and a 4K screen, the card produced smaller, higher-quality files than x264 at the speed recording requires.
- **H.265 on the processor** cannot keep up live at large sizes. In that case the recording is nearly lossless and is compressed when it ends.

## ffmpeg

`velora-ffmpeg.exe` is ffmpeg with just what this needs: 14 MB instead of 230. It is built with `ffmpeg/build.sh` in MSYS2, and `build.rs` puts it next to the programs. It has its own license, GPL 3, because it includes x264 and x265: it is a separate program that Velora calls, and it is always distributed with `velora-ffmpeg-license.txt`.

## Options

`--area`, `--copy-area`, `--screen`, `--copy-screen`, `--video`, `--stop`, `--later` and `--quit`. If it is already open, the command goes to the running instance.

## Testing

- `VELORA_SHEETS=<folder> cargo test -p velora-capture painted` writes images of the editor in both themes.
- `cargo test -p velora-capture -- --ignored` records a corner of the screen for two seconds and deletes it.
- In a development build, `VELORA_SEEN` lets the controls appear in captures, and `VELORA_SLOW_CAPTURE` records with GDI.
