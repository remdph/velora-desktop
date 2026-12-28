//! What comes out: files saved over the ones there were, exported to others, and paper.

use crate::engine::Books;
use crate::geometry::{Affine, Point, size};
use crate::marks::{self, Mark};
use crate::pdf::{self, Order, Origin, Print};
use crate::picture::{self, Format};
use crate::sheet::{BLANK, Page};
use crate::tone::{self, Tone};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use velora_core::gfx::{Gfx, Pixels, rect};
use velora_core::i18n::tr;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::{REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW};
use windows::Win32::Storage::Xps::{DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
use windows::Win32::UI::Controls::Dialogs::*;
use windows::core::{HSTRING, PCWSTR};

/// A page as the user has left it, with all that is needed to make it somewhere else.
#[derive(Clone)]
pub struct Spec {
    pub page: Page,
    /// `None` when they are the ones the file had.
    pub marks: Option<Vec<Mark>>,
    /// Of a picture, where it is.
    pub file: Option<PathBuf>,
    /// Its pixels, if they are known already.
    pub base: Option<Arc<Pixels>>,
}

impl Spec {
    fn pixels(&self) -> Result<Arc<Pixels>, String> {
        if let Some(p) = self.page.pixels.as_ref().or(self.base.as_ref()) {
            return Ok(p.clone());
        }
        let file = self.file.as_ref().ok_or("there is no picture")?;
        picture::decode(file, self.page.leaf.index, u32::MAX).map(Arc::new).map_err(|e| picture::trouble(&e))
    }

    fn painted(&self) -> &[Mark] {
        self.marks.as_deref().unwrap_or_default()
    }
}

/// A picture with everything that was done to it, at the size it is to have.
pub fn picture(gfx: &Gfx, spec: &Spec) -> Result<Arc<Pixels>, String> {
    let page = &spec.page;
    let base = spec.pixels()?;
    // In a PDF it is measured in points, and it has as many pixels as it had.
    let factor = base.width as f32 / page.size.0;
    let room = page.room();
    let (w, h) = page.target.unwrap_or(((room.0 * factor).round().max(1.0) as u32, (room.1 * factor).round().max(1.0) as u32));
    let same_size = (w as f32 - room.0 * factor).abs() < 0.6 && (h as f32 - room.1 * factor).abs() < 0.6;
    if page.turn == 0 && !page.mirror && page.crop.is_none() && page.tone == Tone::default() && spec.painted().is_empty() && same_size {
        return Ok(base);
    }
    if base.width.max(base.height).max(w).max(h) > picture::LIMIT {
        return Err(tr("The picture is too large to be changed: at most, 16384 pixels on a side.", "La imagen es demasiado grande para cambiarla: como mucho, 16384 píxeles de lado.").into());
    }
    let run = || -> windows::core::Result<Pixels> {
        let mut bitmap = gfx.bitmap(&base)?;
        if page.tone != Tone::default() {
            bitmap = tone::apply(gfx, &bitmap, &page.tone)?;
        }
        let there = page.seen().then(Affine::scale(w as f32 / room.0, h as f32 / room.1));
        let made = gfx.offscreen(w, h, |c| unsafe {
            // Pixel by pixel when they are the same ones: nothing is lost.
            let filter = if same_size { D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR } else { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC };
            c.dc.SetTransform(&there.matrix());
            c.dc.DrawBitmap(&bitmap, Some(&rect(0.0, 0.0, page.size.0, page.size.1)), 1.0, filter, None, None);
            c.dc.SetTransform(&Affine::SAME.matrix());
            marks::paint_all(c, gfx, there, spec.painted())
        })?;
        gfx.read(&made)
    };
    run().map(Arc::new).map_err(|e| e.message())
}

/// Any page as a picture, with so many pixels per inch if it is not one already.
pub fn page(books: &mut Books, spec: &Spec, dpi: f32) -> Result<Arc<Pixels>, String> {
    let (open, gfx) = books.parts()?;
    if spec.page.picture {
        return picture(gfx, spec);
    }
    let k = dpi / 72.0;
    let (w, h) = spec.page.room();
    let px = (((w * k).round() as u32).max(1), ((h * k).round() as u32).max(1));
    if spec.page.leaf == BLANK {
        let white = Pixels { width: px.0, height: px.1, data: vec![255; px.0 as usize * px.1 as usize * 4] };
        return with_marks(gfx, white, spec, k).map(Arc::new);
    }
    let book = open.get(&spec.page.leaf.source).ok_or("the document is closed")?;
    let part = spec.page.part();
    let full = Affine::shift(-part.left, -part.top).then(Affine::turn(spec.page.turn, size(&part))).then(Affine::scale(k, k));
    let whole = full.area(&rect(0.0, 0.0, spec.page.size.0, spec.page.size.1));
    let measure = |v: f32| v.round() as i32;
    let pixels = book
        .draw(spec.page.leaf.index as usize, spec.page.turn, (measure(size(&whole).0), measure(size(&whole).1)), (measure(-whole.left), measure(-whole.top)), px, false, &|| false)
        .ok_or("a page could not be drawn")?;
    let own;
    let spec = if spec.marks.is_none() {
        own = Spec { marks: Some(book.content(spec.page.leaf.index as usize).marks), ..spec.clone() };
        &own
    } else {
        spec
    };
    with_marks(gfx, pixels, spec, k).map(Arc::new)
}

fn with_marks(gfx: &Gfx, pixels: Pixels, spec: &Spec, k: f32) -> Result<Pixels, String> {
    if spec.painted().is_empty() {
        return Ok(pixels);
    }
    let run = || -> windows::core::Result<Pixels> {
        let bitmap = gfx.bitmap(&pixels)?;
        let made = gfx.offscreen(pixels.width, pixels.height, |c| {
            c.blit(&bitmap, 0.0, 0.0);
            marks::paint_all(c, gfx, spec.page.seen().then(Affine::scale(k, k)), spec.painted())
        })?;
        gfx.read(&made)
    };
    run().map_err(|e| e.message())
}

/// Pages as a PDF. `main` is the document they were in, whose other things are kept.
pub fn document(books: &mut Books, specs: &[Spec], main: Option<u32>) -> Result<Vec<u8>, String> {
    let (open, gfx) = books.parts()?;
    let mut orders = Vec::new();
    for spec in specs {
        let page = &spec.page;
        let mut order = Order { from: Origin::Blank(page.size), turn: page.turn, crop: page.crop, marks: spec.marks.clone() };
        if page.picture {
            let untouched = page.tone == Tone::default() && !page.mirror && page.pixels.is_none();
            let raw = spec.file.as_ref().filter(|f| untouched && Format::of(f) == Some(Format::Jpg)).and_then(|f| plain_jpg(f));
            order.from = match raw {
                Some(data) => Origin::Picture(Print::Jpg(data), page.size),
                None => {
                    // Its colours are worked out here. What can be done by the PDF is left to it.
                    let bare = Page { turn: 0, crop: None, target: None, ..page.clone() };
                    let whole = if page.mirror { page.clone() } else { bare };
                    let done = picture(gfx, &Spec { page: whole, marks: if page.mirror { spec.marks.clone() } else { None }, ..spec.clone() })?;
                    if page.mirror {
                        (order.turn, order.crop, order.marks) = (0, None, Some(Vec::new()));
                        Origin::Picture(Print::Pixels(done), page.room())
                    } else {
                        Origin::Picture(Print::Pixels(done), page.size)
                    }
                }
            };
            order.marks.get_or_insert_default();
        } else if page.leaf != BLANK {
            let index = page.leaf.index as usize;
            order.from = if main == Some(page.leaf.source) {
                Origin::Own(index)
            } else {
                Origin::Other(open.get(&page.leaf.source).ok_or("a document is closed")?, index)
            };
        }
        orders.push(order);
    }
    let main = main.map(|m| open.get(&m).ok_or("the document is closed")).transpose()?;
    pdf::compose(main, &orders, gfx)
}

/// A JPG as it is, unless it has to be turned to be seen.
fn plain_jpg(file: &Path) -> Option<Arc<Vec<u8>>> {
    let data = std::fs::read(file).ok()?;
    // Of four colours, only some programs show them well inside a PDF.
    let start = data.windows(4).position(|w| w[0] == 0xFF && matches!(w[1], 0xC0..=0xC2) && w[2] == 0)?;
    let colours = *data.get(start + 9)?;
    let turned = data.windows(6).take(65_536).position(|w| w == b"Exif\0\0").is_some() && {
        let shape = picture::shape(file).ok()?;
        let (h, w) = (u16::from_be_bytes([data[start + 5], data[start + 6]]) as f32, u16::from_be_bytes([data[start + 7], data[start + 8]]) as f32);
        // Upside down looks the same from its size: with doubts, it is made again.
        shape.sizes[0] != (w, h) || has_turn(&data)
    };
    (colours != 4 && !turned).then(|| Arc::new(data))
}

/// Whether the camera wrote down any turn that is not "none".
fn has_turn(data: &[u8]) -> bool {
    let end = data.len().min(65_536);
    let tag = |w: &[u8]| w[..2] == [0x01, 0x12] && w[2..4] == [0, 3] && w[9] > 1 || w[..2] == [0x12, 0x01] && w[2..4] == [3, 0] && w[8] > 1;
    data[..end].windows(10).any(tag)
}

/// Writes a file so that there is never half of it: beside it first, and then in its place.
pub fn put(path: &Path, data: &[u8]) -> Result<(), String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let fresh = path.with_file_name(format!("~{name}.velora"));
    let run = || -> std::io::Result<()> {
        std::fs::write(&fresh, data)?;
        if !path.exists() {
            return std::fs::rename(&fresh, path);
        }
        // Keeps its dates of creation, its permissions and what else Windows knows about it.
        let replaced = unsafe { ReplaceFileW(&HSTRING::from(path), &HSTRING::from(fresh.as_path()), PCWSTR::null(), REPLACEFILE_IGNORE_MERGE_ERRORS, None, None) };
        replaced.map_err(std::io::Error::from).or_else(|_| std::fs::rename(&fresh, path))
    };
    run().map_err(|e| {
        let _ = std::fs::remove_file(&fresh);
        e.to_string().split(" (os error").next().unwrap_or_default().to_owned()
    })
}

/// How something is exported.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Pdf,
    Picture(Format),
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::Picture(f) => f.name(),
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Picture(f) => f.extension(),
        }
    }
}

/// Writes pages somewhere else. Those that do not fit in one file go in several, with a number each.
pub fn export(books: &mut Books, specs: &[Spec], main: Option<u32>, kind: Kind, quality: f32, dpi: f32, to: &Path) -> Result<Vec<PathBuf>, String> {
    let Kind::Picture(format) = kind else {
        put(to, &document(books, specs, main)?)?;
        return Ok(vec![to.to_owned()]);
    };
    let like = |s: &Spec| s.file.clone();
    if format == Format::Tiff || specs.len() == 1 {
        let pages = specs.iter().map(|s| page(books, s, dpi)).collect::<Result<Vec<_>, _>>()?;
        let data = picture::encode(&pages, format, quality, dpi as f64, specs.first().and_then(like).as_deref()).map_err(|e| picture::trouble(&e))?;
        put(to, &data)?;
        return Ok(vec![to.to_owned()]);
    }
    let (stem, digits) = (to.file_stem().unwrap_or_default().to_string_lossy().into_owned(), specs.len().to_string().len());
    let mut done = Vec::new();
    for (i, spec) in specs.iter().enumerate() {
        let pixels = page(books, spec, dpi)?;
        let data = picture::encode(&[pixels], format, quality, dpi as f64, like(spec).as_deref()).map_err(|e| picture::trouble(&e))?;
        let path = to.with_file_name(format!("{stem} {:0digits$}.{}", i + 1, format.extension()));
        put(&path, &data)?;
        done.push(path);
    }
    Ok(done)
}

// Paper.

/// Where to print, and which pages, counting from 0.
pub struct Printing {
    dc: isize,
    pub pages: Vec<usize>,
}

/// Asks the user with the dialog of Windows. `None` if they thought better of it.
pub fn ask_printer(owner: HWND, count: usize, current: usize) -> Option<Printing> {
    let mut ranges = [PRINTPAGERANGE { nFromPage: 1, nToPage: count as u32 }; 10];
    let mut ask = PRINTDLGEXW {
        lStructSize: size_of::<PRINTDLGEXW>() as u32,
        hwndOwner: owner,
        Flags: PD_RETURNDC | PD_USEDEVMODECOPIESANDCOLLATE | PD_NOSELECTION | PD_ALLPAGES,
        nMaxPageRanges: ranges.len() as u32,
        lpPageRanges: ranges.as_mut_ptr(),
        nMinPage: 1,
        nMaxPage: count as u32,
        nCopies: 1,
        nStartPage: START_PAGE_GENERAL,
        ..Default::default()
    };
    if let Err(e) = unsafe { PrintDlgExW(&mut ask) } {
        velora_core::log!("print: {e}");
        return None;
    }
    if ask.dwResultAction != PD_RESULT_PRINT || ask.hDC.is_invalid() {
        return None;
    }
    let pages = if ask.Flags.contains(PD_CURRENTPAGE) {
        vec![current]
    } else if ask.Flags.contains(PD_PAGENUMS) {
        ranges[..(ask.nPageRanges as usize).min(ranges.len())].iter().flat_map(|r| r.nFromPage..=r.nToPage).map(|p| p.saturating_sub(1) as usize).filter(|p| *p < count).collect()
    } else {
        (0..count).collect()
    };
    Some(Printing { dc: ask.hDC.0 as isize, pages })
}

/// How a page of some size goes on a sheet of paper: turned if it fits better, as large as it can, in the middle.
/// Everything in the pixels of the printer; what is printed is no larger than `natural` when that is given.
pub fn on_paper((w, h): Point, paper: Point, natural: Option<f32>) -> (bool, f32, Point) {
    let turned = (w > h) != (paper.0 > paper.1) && (w / h - 1.0).abs() > 0.02;
    let (w, h) = if turned { (h, w) } else { (w, h) };
    let fits = (paper.0 / w).min(paper.1 / h);
    let factor = natural.map_or(fits, |n| fits.min(n));
    (turned, factor, ((paper.0 - w * factor) / 2.0, (paper.1 - h * factor) / 2.0))
}

/// Prints them. It takes a while: each page is drawn as fine as the printer needs.
pub fn print(books: &mut Books, specs: &[Spec], to: Printing, title: &str) -> Result<(), String> {
    let dc = HDC(to.dc as *mut _);
    let run = |books: &mut Books| -> Result<(), String> {
        unsafe {
            let name = HSTRING::from(title);
            let info = DOCINFOW { cbSize: size_of::<DOCINFOW>() as i32, lpszDocName: PCWSTR(name.as_ptr()), ..Default::default() };
            if StartDocW(dc, &info) <= 0 {
                return Err(tr("The printer does not answer.", "La impresora no responde.").into());
            }
            let paper = (GetDeviceCaps(Some(dc), HORZRES) as f32, GetDeviceCaps(Some(dc), VERTRES) as f32);
            let fine = GetDeviceCaps(Some(dc), LOGPIXELSX).max(72) as f32;
            for index in &to.pages {
                let Some(spec) = specs.get(*index) else { continue };
                let room = spec.page.room();
                let natural = (!spec.page.picture).then_some(fine / 72.0);
                let (turned, factor, at) = on_paper(room, paper, natural);
                // More than this is not seen on paper, and takes for ever.
                let dpi = (factor * 72.0).min(300.0);
                let mut spec = spec.clone();
                if turned {
                    spec.page.rotate(1);
                }
                let pixels = page(books, &spec, dpi)?;
                let (w, h) = if turned { (room.1, room.0) } else { room };
                if StartPage(dc) <= 0 {
                    return Err(tr("The printer stopped.", "La impresora se ha detenido.").into());
                }
                SetStretchBltMode(dc, HALFTONE);
                let header = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: pixels.width as i32,
                        biHeight: -(pixels.height as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                StretchDIBits(
                    dc, at.0 as i32, at.1 as i32, (w * factor) as i32, (h * factor) as i32, 0, 0, pixels.width as i32, pixels.height as i32,
                    Some(pixels.data.as_ptr().cast()), &header, DIB_RGB_COLORS, SRCCOPY,
                );
                EndPage(dc);
            }
            EndDoc(dc);
            Ok(())
        }
    };
    let result = run(books);
    let _ = unsafe { DeleteDC(dc) };
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::marks::{Form, RED};
    use crate::sheet::Leaf;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    /// Four by two, each pixel different.
    fn small() -> Arc<Pixels> {
        let data = (0..8u8).flat_map(|i| [i * 30, 255 - i * 20, i * 10, 255]).collect();
        Arc::new(Pixels { width: 4, height: 2, data })
    }

    fn spec(change: impl FnOnce(&mut Page)) -> Spec {
        let mut page = Page::new(0, Leaf { source: 0, index: 0 }, (4.0, 2.0), true);
        change(&mut page);
        Spec { page, marks: None, file: None, base: Some(small()) }
    }

    fn made(spec: &Spec) -> Arc<Pixels> {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        picture(&Gfx::new().unwrap(), spec).unwrap()
    }

    /// Which of the original pixels each one is.
    fn which(p: &Pixels) -> Vec<u8> {
        p.data.as_chunks::<4>().0.iter().map(|p| p[0] / 30).collect()
    }

    #[test]
    fn turning_a_picture_loses_nothing() {
        let p = made(&spec(|p| p.rotate(1)));
        assert_eq!((p.width, p.height, which(&p)), (2, 4, vec![4, 0, 5, 1, 6, 2, 7, 3]));
        let p = made(&spec(|p| p.flip(true)));
        assert_eq!(which(&p), [3, 2, 1, 0, 7, 6, 5, 4]);
        let p = made(&spec(|p| {
            p.rotate(1);
            p.flip(false);
        }));
        assert_eq!(which(&p), [7, 3, 6, 2, 5, 1, 4, 0]);
        let p = made(&spec(|p| p.cut(&rect(1.0, 1.0, 2.0, 1.0))));
        assert_eq!((p.width, p.height, which(&p)), (2, 1, vec![5, 6]));
        assert!(Arc::ptr_eq(&made(&Spec { base: Some(small()), ..spec(|_| {}) }), &small()) || which(&made(&spec(|_| {}))) == [0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn marks_go_with_the_picture_and_so_does_its_size() {
        let mut s = spec(|p| {
            p.target = Some((400, 200));
            p.rotate(1);
        });
        let mut block = Mark { to: (1.0, 1.0), width: 0.0, line: None, fill: Some(RED), ..Mark::new(Form::Box, (0.0, 0.0)) };
        block.width = 0.0;
        s.marks = Some(vec![block]);
        let p = made(&s);
        assert_eq!((p.width, p.height), (200, 400));
        let at = |x: usize, y: usize| p.data[(y * 200 + x) * 4 + 2];
        assert!(at(150, 50) == RED[0] && at(50, 50) != RED[0], "the corner went to the right");
    }

    #[test]
    fn files_are_replaced_whole() {
        let folder = std::env::temp_dir().join(format!("velora-preview-put-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("año nuevo.pdf");
        put(&path, b"one").unwrap();
        put(&path, b"another").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"another");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1, "nothing is left beside it");
        assert!(put(&folder.join("no/where.pdf"), b"x").is_err());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_page_goes_on_paper_the_way_it_fits() {
        // A4 at 600 points per inch, almost: a page of the same size is not made larger.
        let paper = (4760.0, 6812.0);
        let (turned, factor, at) = on_paper((595.0, 842.0), paper, Some(600.0 / 72.0));
        assert!(!turned && factor <= 600.0 / 72.0 && at.0 >= 0.0 && at.1 >= 0.0);
        let (turned, factor, _) = on_paper((842.0, 595.0), paper, None);
        assert!(turned && (factor - 8.0).abs() < 0.1);
        // Something small stays at its size, in the middle.
        let (_, factor, at) = on_paper((100.0, 150.0), paper, Some(600.0 / 72.0));
        assert!((factor - 600.0 / 72.0).abs() < 1e-3 && at.0 > 1900.0);
    }

    #[test]
    fn a_jpg_goes_in_a_pdf_as_it_is_unless_it_is_turned() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let folder = std::env::temp_dir().join(format!("velora-preview-jpg-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("a.jpg");
        let red = Arc::new(Pixels { width: 40, height: 40, data: [0, 0, 255, 255].repeat(1600) });
        let mut data = picture::encode(&[red], Format::Jpg, 0.9, 72.0, None).unwrap();
        std::fs::write(&path, &data).unwrap();
        assert_eq!(plain_jpg(&path).map(|d| d.len()), Some(data.len()));
        // Square, so that only what the camera wrote says that it is upside down.
        let exif = b"\xFF\xE1\x00\x22Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x03\0\0\0\0\0\0";
        data.splice(20..20, exif.iter().copied());
        std::fs::write(&path, &data).unwrap();
        assert!(plain_jpg(&path).is_none());
        let _ = std::fs::remove_dir_all(folder);
    }
}
