# Velora Preview

Opens PDFs and images and lets you write on them, fill in forms and organize pages, like Preview on macOS. It is also the quick look: the space bar on a file, in Files or on the desktop, shows it without opening it.

| File | What it does |
| --- | --- |
| `sheet.rs` | The document as the user has left it: pages, order, rotations and marks. Undo means going back to the previous description |
| `marks.rs` | What is written on a page. Its outline is computed only once and serves the screen, images and PDF |
| `geometry.rs`, `view.rs`, `stage.rs` | From page to screen: where each one goes, at what size and what is left to draw |
| `engine.rs` | The worker threads, so that the window never waits |
| `pdfium.rs`, `pdf.rs` | The PDF engine and what is done with it |
| `picture.rs`, `tone.rs`, `erase.rs` | Reading and writing images, their colors and transparency |
| `text.rs`, `read.rs` | Selecting and searching text, including that of photos and scanned pages |
| `output.rs` | Save, export and print |
| `store.rs` | What is remembered: where each document was left, bookmarks and signatures |
| `orders.rs` | Everything that can be requested, with its name, symbol and keys |
| `window.rs`, `bars.rs`, `cards.rs`, `files.rs`, `skin.rs` | The document window |
| `look.rs` | The quick look |
| `pdfium/` | The DLL that ships with Velora, its license and how it is updated |

## What you can do

- **Open:** with a double click, with "Open in Preview" on the right-click menu in Files, on the desktop and in Dock folders, or from "Open with" in any program. For the last one, Velora registers itself for your Windows user (`velora-core/src/integration.rs`) and removes that on uninstall. It does not set itself as the default program.
- **View:** continuous pages, one at a time or two at a time; thumbnails, table of contents, bookmarks, notes and contact sheet; magnifier, full screen and slideshow. The arrows move through the images in the same folder.
- **Write on top:** highlight, underline and strike through; freehand drawing, shapes, text, notes and signatures. Everything can still be changed after saving.
- **Pages:** move, rotate, crop and delete them, insert pages from another PDF or an image, and save some separately.
- **Forms:** text, checkboxes and lists.
- **Redact:** the page is turned into an image, so that the covered text does not remain in the file.
- **Images:** crop, rotate, change size and color, and make a color transparent.
- **Export:** PDF, PNG, JPG, TIFF and the other formats the window offers.

| Action | Key |
| --- | --- |
| Open, save, save as, export, print | `Ctrl+O`, `Ctrl+S`, `Ctrl+Shift+S`, `Ctrl+Shift+E`, `Ctrl+P` |
| Find, next, previous | `Ctrl+F`, `Ctrl+G`, `Ctrl+Shift+G` |
| Zoom in, zoom out, actual size, fit, fit width | `Ctrl++`, `Ctrl+-`, `Ctrl+0`, `Ctrl+9`, `Ctrl+8` |
| Continuous, single page, two pages | `Ctrl+1`, `Ctrl+2`, `Ctrl+3` |
| Sidebar: hide, pages, table of contents, notes, bookmarks, contact sheet | `Ctrl+Alt+1` … `Ctrl+Alt+6` |
| Full screen, slideshow, magnifier | `F11`, `Ctrl+Shift+F`, `` ` `` |
| Next page, previous, go to page | `Alt+↓`, `Alt+↑`, `Ctrl+Alt+G` |
| Next image, previous | `Alt+PgDn`, `Alt+PgUp` |
| Rotate, crop | `Ctrl+L`, `Ctrl+R`, `Ctrl+K` |
| Writing tools | `Ctrl+Shift+A` |
| Highlight, underline, strike through the selection | `Ctrl+Shift+H`, `Ctrl+Shift+U`, `Ctrl+Shift+X` |
| Text, note | `Ctrl+Alt+T`, `Ctrl+Alt+N` |
| Bookmark, information | `Ctrl+D`, `Ctrl+I` |

With macOS shortcuts, `Cmd` acts as `Ctrl` and `Option` as `Alt`.

## How saving works

- **The original is not touched** until you save. Then a new document is assembled next to it and swapped for the old one in a single step, so that a power cut does not leave a half-written file.
- **Marks are normal PDF annotations,** and look the same in other programs. They also carry a key of their own, `VeloraMark`, by which Velora recognizes them when opening the file and lets you keep changing them.
- **A password-protected PDF keeps its password.** What cannot be done is adding one to a PDF that has none: PDFium cannot encrypt.
- **Printing is done as an image,** at the printer's resolution and at most 300 dpi. That is why the text of a PDF printed to another PDF cannot be selected; use export for that.

## PDFium

`velora-pdfium.dll` is Chrome's PDF engine, built by [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries). `pdfium/update.sh` fetches a specific version and checks its SHA-256. It is always distributed with `velora-pdfium-license.txt`. It does not support two threads at once, so everything involving it happens on a single one, in `engine.rs`.

## Quick look

`velora-preview.exe --look <window> <files>`. It shows PDFs, images, text and code, video and audio, and for anything else, what is known about it. The arrows follow the selection, and `Space` or `Esc` closes it. The program stays idle for five minutes so that the next one appears instantly.

## Missing compared with macOS

Setting a password on export, dragging pages to a folder, the lasso, automatic background removal from photos, the filter to reduce PDF size and the share menu.

## Testing

- `cargo test -p velora-preview` includes hand-made documents that the real engine opens.
- `VELORA_SHEETS=<folder> cargo test -p velora-preview` writes images of what it draws.
