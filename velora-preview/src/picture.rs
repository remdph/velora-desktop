//! Files of pictures: reading them, what they say about themselves, and writing them again.

use crate::geometry::Point;
use std::path::Path;
use std::sync::Arc;
use velora_core::gfx::{self, Pixels};
use velora_core::i18n::tr;
use velora_core::win::take_pwstr;
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{PROPBAG2, PROPVARIANT, PropVariantToUInt32WithDefault};
use windows::Win32::System::Com::{IStream, STREAM_SEEK_END, STREAM_SEEK_SET};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{Error, GUID, HSTRING, Interface, PCWSTR, PWSTR, Result, w};

pub use velora_core::preview::{PICTURES as EXTENSIONS, is_picture};

/// Larger than this on a side, the graphics card does not take it whole.
pub const LIMIT: u32 = 16384;

fn decoder(wic: &IWICImagingFactory, path: &Path) -> Result<IWICBitmapDecoder> {
    unsafe { wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand) }
}

fn number(reader: &IWICMetadataQueryReader, name: PCWSTR, usual: u32) -> u32 {
    let mut value = PROPVARIANT::default();
    unsafe { reader.GetMetadataByName(name, &mut value).map_or(usual, |()| PropVariantToUInt32WithDefault(&value, usual)) }
}

/// How the camera was held.
fn turn(frame: &IWICBitmapFrameDecode) -> WICBitmapTransformOptions {
    let how = unsafe { frame.GetMetadataQueryReader() }.map_or(1, |r| number(&r, w!("System.Photo.Orientation"), 1));
    match how {
        2 => WICBitmapTransformFlipHorizontal,
        3 => WICBitmapTransformRotate180,
        4 => WICBitmapTransformFlipVertical,
        5 => WICBitmapTransformOptions(WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0),
        6 => WICBitmapTransformRotate90,
        7 => WICBitmapTransformOptions(WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0),
        8 => WICBitmapTransformRotate270,
        _ => WICBitmapTransformRotate0,
    }
}

fn is_sideways(turn: WICBitmapTransformOptions) -> bool {
    turn.0 & 1 != 0
}

/// What there is in a file, without decoding it.
#[derive(Clone, Debug)]
pub struct Shape {
    /// Each of its frames, the right way up.
    pub sizes: Vec<Point>,
    pub dpi: (f64, f64),
    /// It moves.
    pub moves: bool,
}

pub fn shape(path: &Path) -> Result<Shape> {
    let wic = gfx::wic_factory()?;
    unsafe {
        let decoder = decoder(&wic, path)?;
        let count = decoder.GetFrameCount()?.max(1);
        let moves = decoder.GetContainerFormat()? == GUID_ContainerFormatGif && count > 1;
        if moves {
            // Its frames are only the parts that change.
            let reader = decoder.GetMetadataQueryReader()?;
            let size = (number(&reader, w!("/logscrdesc/Width"), 1) as f32, number(&reader, w!("/logscrdesc/Height"), 1) as f32);
            return Ok(Shape { sizes: vec![size; count as usize], dpi: (96.0, 96.0), moves });
        }
        let mut sizes = Vec::new();
        let mut dpi = (96.0, 96.0);
        for i in 0..count {
            let frame = decoder.GetFrame(i)?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h)?;
            if i == 0 {
                let _ = frame.GetResolution(&mut dpi.0, &mut dpi.1);
            }
            sizes.push(if is_sideways(turn(&frame)) { (h as f32, w as f32) } else { (w as f32, h as f32) });
        }
        // The sizes of an icon are the same picture: only the largest matters.
        if decoder.GetContainerFormat()? == GUID_ContainerFormatIco {
            let best = sizes.iter().map(|s| s.0 * s.1).enumerate().fold((0, 0.0), |b, (i, a)| if a > b.1 { (i, a) } else { b }).0;
            sizes.swap(0, best);
        }
        Ok(Shape { sizes, dpi, moves })
    }
}

/// Decodes a frame, the right way up, and no larger than `limit` on its long side.
pub fn decode(path: &Path, index: u32, limit: u32) -> Result<Pixels> {
    let wic = gfx::wic_factory()?;
    unsafe {
        let decoder = decoder(&wic, path)?;
        let count = decoder.GetFrameCount()?;
        if decoder.GetContainerFormat()? == GUID_ContainerFormatGif && count > 1 {
            return Ok(moving(path, Some(index))?.swap_remove(0).0);
        }
        let frame = decoder.GetFrame(index)?;
        let turn = turn(&frame);
        let mut source: IWICBitmapSource = frame.cast()?;
        let (mut w, mut h) = (0, 0);
        source.GetSize(&mut w, &mut h)?;
        if w.max(h) > limit {
            let factor = limit as f64 / w.max(h) as f64;
            let part = |v: u32| ((v as f64 * factor).round() as u32).max(1);
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(&source, part(w), part(h), WICBitmapInterpolationModeFant)?;
            source = scaler.cast()?;
        }
        // Colours as the screen has them, when the picture says that its own are others.
        source = in_screen_colours(&wic, &decoder.GetFrame(index)?, &source).unwrap_or(source);
        if turn != WICBitmapTransformRotate0 {
            // Turning reads the picture in an order that decoders are slow at: from memory it is not.
            let whole = wic.CreateBitmapFromSource(&source, WICBitmapCacheOnLoad)?;
            let turner = wic.CreateBitmapFlipRotator()?;
            turner.Initialize(&whole, turn)?;
            source = turner.cast()?;
        }
        pixels(&wic, &source)
    }
}

fn in_screen_colours(wic: &IWICImagingFactory, frame: &IWICBitmapFrameDecode, source: &IWICBitmapSource) -> Option<IWICBitmapSource> {
    unsafe {
        let mut count = 0;
        frame.GetColorContexts(&mut [], &mut count).ok()?;
        if count == 0 {
            return None;
        }
        let mut contexts: Vec<Option<IWICColorContext>> = (0..count).map(|_| wic.CreateColorContext().ok()).collect();
        frame.GetColorContexts(&mut contexts, &mut count).ok()?;
        let own = contexts.into_iter().flatten().next()?;
        const SRGB: u32 = 1;
        if own.GetType().ok()? == WICColorContextExifColorSpace && own.GetExifColorSpace().ok()? == SRGB {
            return None;
        }
        let screen = wic.CreateColorContext().ok()?;
        screen.InitializeFromExifColorSpace(SRGB).ok()?;
        let change = wic.CreateColorTransformer().ok()?;
        change.Initialize(source, &own, &screen, &GUID_WICPixelFormat32bppPBGRA).ok()?;
        change.cast().ok()
    }
}

fn pixels(wic: &IWICImagingFactory, source: &IWICBitmapSource) -> Result<Pixels> {
    unsafe {
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(source, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let (mut width, mut height) = (0, 0);
        converter.GetSize(&mut width, &mut height)?;
        let mut data = vec![0u8; width as usize * height as usize * 4];
        converter.CopyPixels(std::ptr::null(), width * 4, &mut data)?;
        Ok(Pixels { width, height, data })
    }
}

/// The frames of a GIF as they are seen, each with the milliseconds it lasts. With `only`, just that one.
pub fn moving(path: &Path, only: Option<u32>) -> Result<Vec<(Pixels, u32)>> {
    let wic = gfx::wic_factory()?;
    unsafe {
        let decoder = decoder(&wic, path)?;
        let count = decoder.GetFrameCount()?;
        let whole = decoder.GetMetadataQueryReader()?;
        let (w, h) = (number(&whole, w!("/logscrdesc/Width"), 1).max(1), number(&whole, w!("/logscrdesc/Height"), 1).max(1));
        let mut canvas = vec![0u8; w as usize * h as usize * 4];
        let mut out = Vec::new();
        for i in 0..count {
            let frame = decoder.GetFrame(i)?;
            let reader = frame.GetMetadataQueryReader()?;
            let (left, top) = (number(&reader, w!("/imgdesc/Left"), 0) as usize, number(&reader, w!("/imgdesc/Top"), 0) as usize);
            let after = number(&reader, w!("/grctlext/Disposal"), 0);
            // Those that say nothing, or too little, are shown at the pace browsers do.
            let delay = match number(&reader, w!("/grctlext/Delay"), 0) * 10 {
                0..20 => 100,
                ms => ms,
            };
            let part = pixels(&wic, &frame.cast()?)?;
            let before = (after == 3).then(|| canvas.clone());
            for y in 0..(part.height as usize).min((h as usize).saturating_sub(top)) {
                for x in 0..(part.width as usize).min((w as usize).saturating_sub(left)) {
                    let from = (y * part.width as usize + x) * 4;
                    if part.data[from + 3] != 0 {
                        let to = ((y + top) * w as usize + x + left) * 4;
                        canvas[to..to + 4].copy_from_slice(&part.data[from..from + 4]);
                    }
                }
            }
            if only.is_none_or(|n| n == i) {
                out.push((Pixels { width: w, height: h, data: canvas.clone() }, delay));
                if only.is_some() {
                    return Ok(out);
                }
            }
            // Four hours of video as a GIF would not fit in memory.
            if out.len() * canvas.len() > 1_500_000_000 {
                break;
            }
            match (after, before) {
                (2, _) => {
                    for y in top..(top + part.height as usize).min(h as usize) {
                        let row = y * w as usize * 4;
                        canvas[row + left.min(w as usize) * 4..row + (left + part.width as usize).min(w as usize) * 4].fill(0);
                    }
                }
                (3, Some(before)) => canvas = before,
                _ => {}
            }
        }
        if out.is_empty() { Err(Error::empty()) } else { Ok(out) }
    }
}

// Writing.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpg,
    Tiff,
    Heic,
    Bmp,
    Gif,
}

pub const FORMATS: [Format; 5] = [Format::Jpg, Format::Png, Format::Tiff, Format::Heic, Format::Bmp];

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpg => "JPEG",
            Self::Tiff => "TIFF",
            Self::Heic => "HEIC",
            Self::Bmp => "BMP",
            Self::Gif => "GIF",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpg => "jpg",
            Self::Tiff => "tiff",
            Self::Heic => "heic",
            Self::Bmp => "bmp",
            Self::Gif => "gif",
        }
    }

    pub fn of(path: &Path) -> Option<Self> {
        Some(match path.extension()?.to_string_lossy().to_lowercase().as_str() {
            "png" => Self::Png,
            "jpg" | "jpeg" | "jpe" | "jfif" => Self::Jpg,
            "tif" | "tiff" => Self::Tiff,
            "heic" | "heif" => Self::Heic,
            "bmp" | "dib" => Self::Bmp,
            "gif" => Self::Gif,
            _ => return None,
        })
    }

    pub fn has_quality(self) -> bool {
        matches!(self, Self::Jpg | Self::Heic)
    }

    fn has_clear(self) -> bool {
        matches!(self, Self::Png | Self::Tiff | Self::Heic)
    }

    fn container(self) -> GUID {
        match self {
            Self::Png => GUID_ContainerFormatPng,
            Self::Jpg => GUID_ContainerFormatJpeg,
            Self::Tiff => GUID_ContainerFormatTiff,
            Self::Heic => GUID_ContainerFormatHeif,
            Self::Bmp => GUID_ContainerFormatBmp,
            Self::Gif => GUID_ContainerFormatGif,
        }
    }

    /// Whether this computer can write it. HEIC needs something from the store of Windows.
    pub fn is_there(self) -> bool {
        self != Self::Heic || encode(&[Arc::new(Pixels { width: 64, height: 64, data: vec![255; 64 * 64 * 4] })], self, 0.8, 72.0, None).is_ok()
    }
}

/// Writes pictures as a file. Only TIFF takes more than one. What the original said about itself, such as when it was
/// taken, goes with it.
pub fn encode(pages: &[Arc<Pixels>], format: Format, quality: f32, dpi: f64, like: Option<&Path>) -> Result<Vec<u8>> {
    let wic = gfx::wic_factory()?;
    unsafe {
        let stream: IStream = SHCreateMemStream(None).ok_or_else(Error::empty)?;
        let encoder = wic.CreateEncoder(&format.container(), std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        for (i, p) in pages.iter().enumerate() {
            let (mut frame, mut options) = (None, None);
            encoder.CreateNewFrame(&mut frame, &mut options)?;
            let frame = frame.ok_or_else(Error::empty)?;
            if let (true, Some(options)) = (format.has_quality(), &options) {
                let mut name: Vec<u16> = "ImageQuality".encode_utf16().chain([0]).collect();
                let property = PROPBAG2 { pstrName: PWSTR(name.as_mut_ptr()), ..Default::default() };
                options.Write(1, &property, &VARIANT::from(quality.clamp(0.0, 1.0)))?;
            }
            frame.Initialize(options.as_ref())?;
            frame.SetSize(p.width, p.height)?;
            frame.SetResolution(dpi, dpi)?;
            let clear = format.has_clear() && p.data.as_chunks::<4>().0.iter().any(|p| p[3] != 255);
            let mut kind = if clear { GUID_WICPixelFormat32bppBGRA } else { GUID_WICPixelFormat24bppBGR };
            frame.SetPixelFormat(&mut kind)?;
            if i == 0
                && let Some(like) = like
            {
                let _ = keep_facts(&wic, like, format, &frame);
            }
            let data = if clear { None } else { Some(on_white(p)) };
            let from = data.as_deref().unwrap_or(&p.data);
            let layout = if clear { GUID_WICPixelFormat32bppPBGRA } else { GUID_WICPixelFormat32bppBGR };
            let source = wic.CreateBitmapFromMemory(p.width, p.height, &layout, p.width * 4, from)?;
            let converter = wic.CreateFormatConverter()?;
            converter.Initialize(&source, &kind, WICBitmapDitherTypeErrorDiffusion, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
            frame.WriteSource(&converter, std::ptr::null())?;
            frame.Commit()?;
        }
        encoder.Commit()?;
        let mut size = 0;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut data = vec![0u8; size as usize];
        stream.Read(data.as_mut_ptr().cast(), size as u32, None).ok()?;
        Ok(data)
    }
}

/// What is clear becomes white, instead of the black that is below.
fn on_white(p: &Pixels) -> Vec<u8> {
    let mut data = p.data.clone();
    for p in data.as_chunks_mut::<4>().0.iter_mut().filter(|p| p[3] != 255) {
        let rest = 255 - p[3];
        (0..3).for_each(|i| p[i] = p[i].saturating_add(rest));
        p[3] = 255;
    }
    data
}

fn keep_facts(wic: &IWICImagingFactory, like: &Path, format: Format, frame: &IWICBitmapFrameEncode) -> Result<()> {
    unsafe {
        let decoder = decoder(wic, like)?;
        if decoder.GetContainerFormat()? != format.container() {
            return Ok(());
        }
        let from: IWICMetadataBlockReader = decoder.GetFrame(0)?.cast()?;
        frame.cast::<IWICMetadataBlockWriter>()?.InitializeFromBlockReader(&from)?;
        // It has been turned already.
        let writer = frame.GetMetadataQueryWriter()?;
        let _ = writer.SetMetadataByName(w!("System.Photo.Orientation"), &PROPVARIANT::from(1u16));
        Ok(())
    }
}

/// The same picture with another size.
pub fn resized(p: &Pixels, (w, h): (u32, u32)) -> Result<Pixels> {
    if (p.width, p.height) == (w, h) {
        return Ok(Pixels { width: p.width, height: p.height, data: p.data.clone() });
    }
    let wic = gfx::wic_factory()?;
    unsafe {
        let source = wic.CreateBitmapFromMemory(p.width, p.height, &GUID_WICPixelFormat32bppPBGRA, p.width * 4, &p.data)?;
        let scaler = wic.CreateBitmapScaler()?;
        let how = if w < p.width { WICBitmapInterpolationModeFant } else { WICBitmapInterpolationModeHighQualityCubic };
        scaler.Initialize(&source, w.max(1), h.max(1), how)?;
        pixels(&wic, &scaler.cast()?)
    }
}

// What a file says about itself.

const FACTS: [&str; 22] = [
    "System.Image.Dimensions", "System.Image.HorizontalResolution", "System.Image.BitDepth", "System.Image.ColorSpace", "System.Photo.DateTaken",
    "System.Photo.CameraManufacturer", "System.Photo.CameraModel", "System.Photo.LensModel", "System.Photo.FNumber", "System.Photo.ExposureTime",
    "System.Photo.ISOSpeed", "System.Photo.ExposureBias", "System.Photo.FocalLength", "System.Photo.FocalLengthInFilm", "System.Photo.Flash",
    "System.Photo.MeteringMode", "System.Photo.WhiteBalance", "System.GPS.Latitude", "System.GPS.Longitude", "System.GPS.Altitude", "System.Author", "System.Copyright",
];

/// Names and values as Windows shows them, in its own language.
pub fn facts(path: &Path) -> Vec<(String, String)> {
    facts_of(path, &FACTS)
}

pub fn facts_of(path: &Path, names: &[&str]) -> Vec<(String, String)> {
    let run = || -> Result<Vec<(String, String)>> {
        unsafe {
            let store: IPropertyStore = SHGetPropertyStoreFromParsingName(&HSTRING::from(path), None, GPS_BESTEFFORT)?;
            let one = |name: &&str| {
                let mut key = Default::default();
                PSGetPropertyKeyFromName(&HSTRING::from(*name), &mut key).ok()?;
                let value = store.GetValue(&key).ok()?;
                let text = take_pwstr(PSFormatForDisplayAlloc(&key, &value, PDFF_DEFAULT).ok()?);
                let mut about: Option<IPropertyDescription> = None;
                PSGetPropertyDescription(&key, &IPropertyDescription::IID, (&raw mut about).cast()).ok()?;
                let about = about?;
                let label = take_pwstr(about.GetDisplayName().ok()?);
                (!text.trim().is_empty()).then_some((label, text.replace(['\u{200E}', '\u{200F}'], "")))
            };
            Ok(names.iter().filter_map(one).collect())
        }
    };
    run().unwrap_or_default()
}

/// Size of a file in words.
pub fn weight(bytes: u64) -> String {
    let n = bytes as f64;
    match bytes {
        0..1000 => format!("{bytes} bytes"),
        1000..1_000_000 => format!("{:.0} KB", (n / 1e3).max(1.0)),
        1_000_000..100_000_000 => format!("{:.1} MB", n / 1e6),
        100_000_000..1_000_000_000 => format!("{:.0} MB", n / 1e6),
        _ => format!("{:.2} GB", n / 1e9),
    }
}

/// Why a file cannot be seen.
pub fn trouble(e: &Error) -> String {
    match e.code().0 as u32 {
        // There is no decoder for it, or it did not start.
        0x8898_2F50 | 0x8898_2F07 | 0x8898_2F8B => {
            tr("Windows needs an extension from its store to open this kind of picture.", "Windows necesita una extensión de su tienda para abrir este tipo de imagen.").into()
        }
        // A bad image, header or stream.
        0x8898_2F60 | 0x8898_2F61 | 0x8898_2F70 => tr("The file is damaged.", "El archivo está dañado.").into(),
        _ => e.message(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    fn start() -> std::path::PathBuf {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let folder = std::env::temp_dir().join(format!("velora-preview-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// Left half red and half see-through, right half blue.
    fn picture() -> Arc<Pixels> {
        let data = (0..60 * 30).flat_map(|i| if i % 60 < 30 { [0, 0, 128, 128] } else { [255, 0, 0, 255] }).collect();
        Arc::new(Pixels { width: 60, height: 30, data })
    }

    fn at(p: &Pixels, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * p.width + x) * 4) as usize;
        [p.data[i], p.data[i + 1], p.data[i + 2], p.data[i + 3]]
    }

    fn near(a: [u8; 4], b: [u8; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 9)
    }

    #[test]
    fn every_format_is_written_and_read_back() {
        let folder = start();
        for format in [Format::Png, Format::Jpg, Format::Tiff, Format::Bmp, Format::Gif] {
            let path = folder.join(format!("a.{}", format.extension()));
            std::fs::write(&path, encode(&[picture()], format, 0.95, 144.0, None).unwrap()).unwrap();
            let shape = shape(&path).unwrap();
            assert_eq!((shape.sizes.len(), shape.sizes[0], Format::of(&path)), (1, (60.0, 30.0), Some(format)));
            let back = decode(&path, 0, LIMIT).unwrap();
            assert!(near(at(&back, 50, 15), [255, 0, 0, 255]), "{format:?}: {:?}", at(&back, 50, 15));
            let left = at(&back, 10, 15);
            let expected = if format.has_clear() { [0, 0, 128, 128] } else { [127, 127, 255, 255] };
            assert!(near(left, expected) || format == Format::Gif, "{format:?}: {left:?}");
        }
        // A smaller one, for a thumbnail.
        let small = decode(&folder.join("a.png"), 0, 20).unwrap();
        assert_eq!((small.width, small.height), (20, 10));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_tiff_takes_several_pages() {
        let folder = start();
        let path = folder.join("many.tiff");
        let other = Arc::new(Pixels { width: 20, height: 40, data: [0, 255, 0, 255].repeat(800) });
        std::fs::write(&path, encode(&[picture(), other], Format::Tiff, 1.0, 96.0, None).unwrap()).unwrap();
        let s = shape(&path).unwrap();
        assert_eq!((s.sizes, s.moves), (vec![(60.0, 30.0), (20.0, 40.0)], false));
        assert_eq!(at(&decode(&path, 1, LIMIT).unwrap(), 5, 5), [0, 255, 0, 255]);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_photo_is_shown_and_saved_the_right_way_up() {
        let folder = start();
        let (path, again) = (folder.join("side.jpg"), folder.join("again.jpg"));
        // The camera was on its side: the picture is stored lying down.
        let mut data = encode(&[picture()], Format::Jpg, 0.95, 72.0, None).unwrap();
        let exif = b"\xFF\xE1\x00\x22Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let after = 2 + 2 + u16::from_be_bytes([data[4], data[5]]) as usize;
        data.splice(after..after, exif.iter().copied());
        std::fs::write(&path, data).unwrap();
        let s = shape(&path).unwrap();
        assert_eq!(s.sizes, [(30.0, 60.0)]);
        let up = decode(&path, 0, LIMIT).unwrap();
        assert_eq!((up.width, up.height), (30, 60));
        assert!(near(at(&up, 15, 50), [255, 0, 0, 255]), "the right side goes down: {:?}", at(&up, 15, 50));
        // Once it is turned, it does not say that it has to be.
        std::fs::write(&again, encode(&[Arc::new(up)], Format::Jpg, 0.95, 72.0, Some(&path)).unwrap()).unwrap();
        assert_eq!(shape(&again).unwrap().sizes, [(30.0, 60.0)]);
        assert!(near(at(&decode(&again, 0, LIMIT).unwrap(), 15, 50), [255, 0, 0, 255]));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn sizes_are_changed() {
        start();
        let p = resized(&picture(), (30, 15)).unwrap();
        assert_eq!((p.width, p.height), (30, 15));
        assert!(near(at(&p, 25, 7), [255, 0, 0, 255]));
        assert_eq!(resized(&picture(), (60, 30)).unwrap().data, picture().data);
    }

    #[test]
    fn a_gif_is_put_together_from_its_pieces() {
        let folder = start();
        let path = folder.join("moves.gif");
        // Four by two: red, and then a blue square on its right that lasts half a second.
        let gif: &[u8] = &[
            b'G', b'I', b'F', b'8', b'9', b'a', 4, 0, 2, 0, 0x91, 0, 0, 255, 0, 0, 0, 0, 255, 0, 255, 0, 0, 0, 0,
            0x21, 0xF9, 4, 4, 10, 0, 0, 0, 0x2C, 0, 0, 0, 0, 4, 0, 2, 0, 0, 2, 3, 0x84, 0x8F, 0x05, 0,
            0x21, 0xF9, 4, 4, 50, 0, 0, 0, 0x2C, 2, 0, 0, 0, 2, 0, 2, 0, 0, 2, 2, 0x8C, 0x53, 0, 0x3B,
        ];
        std::fs::write(&path, gif).unwrap();
        let s = shape(&path).unwrap();
        assert_eq!((s.sizes.len(), s.sizes[0], s.moves), (2, (4.0, 2.0), true));
        let frames = moving(&path, None).unwrap();
        assert_eq!(frames.iter().map(|f| f.1).collect::<Vec<_>>(), [100, 500]);
        assert_eq!(at(&frames[1].0, 0, 0), [0, 0, 255, 255], "what does not change stays");
        assert_eq!(at(&frames[1].0, 3, 1), [255, 0, 0, 255]);
        assert_eq!(decode(&path, 1, LIMIT).unwrap().data, frames[1].0.data);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn weights_are_said_as_people_do() {
        assert_eq!((weight(900), weight(1500), weight(2_340_000)), ("900 bytes".into(), "2 KB".into(), "2.3 MB".into()));
    }
}
