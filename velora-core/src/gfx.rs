//! Direct2D rendering on DirectComposition swap chains.
//!
//! Everything is laid out in physical pixels; callers scale by the monitor DPI themselves.

use crate::anim::{Course, PIECE, Spring};
use crate::pace::Pace;
use crate::texts::Texts;
use crate::theme::Color;
use crate::wallpapers::Picture;
use std::cell::Cell;
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::{HMODULE, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::{BITMAP, DeleteObject, GetObjectW, HBITMAP};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{PROPBAG2, PROPVARIANT, PropVariantToUInt32WithDefault};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{IShellItemImageFactory, SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::WindowsAndMessaging::HICON;
use windows::core::{HSTRING, Interface, PWSTR, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

pub use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F as RectF;
pub use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap1 as Bitmap, ID2D1DeviceContext as DeviceContext};
pub use windows::Win32::Graphics::DirectWrite::{IDWriteTextFormat as Font, IDWriteTextLayout as TextLayout};

pub const REGULAR: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT_NORMAL;
pub const SEMIBOLD: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT_SEMI_BOLD;

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> RectF {
    RectF { left: x, top: y, right: x + w, bottom: y + h }
}

pub fn contains(r: &RectF, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// Premultiplied BGRA pixels, kept on the CPU so bitmaps survive a lost GPU device.
#[derive(Clone)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Pixels {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

pub fn wic_factory() -> Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

fn copy_pixels(wic: &IWICImagingFactory, source: &IWICBitmapSource) -> Result<Pixels> {
    unsafe {
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(
            source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let (mut width, mut height) = (0, 0);
        converter.GetSize(&mut width, &mut height)?;
        let mut data = vec![0u8; (width * height * 4) as usize];
        converter.CopyPixels(std::ptr::null(), width * 4, &mut data)?;
        Ok(Pixels { width, height, data })
    }
}

/// Decodes an image that is in memory, such as a PNG. Nothing keeps the data afterwards.
pub fn pixels_from_memory(wic: &IWICImagingFactory, data: &[u8]) -> Result<Pixels> {
    unsafe {
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(data)?;
        let decoder = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        copy_pixels(wic, &decoder.GetFrame(0)?.cast()?)
    }
}

/// Decodes a picture, the right way up and no larger than `limit` on its long side.
pub fn pixels_from_picture(wic: &IWICImagingFactory, picture: &Picture, limit: u32) -> Result<Pixels> {
    unsafe {
        let decoder = match picture {
            Picture::File(path) => wic.CreateDecoderFromFilename(
                &HSTRING::from(path.as_str()),
                None,
                windows::Win32::Foundation::GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )?,
            Picture::Memory(data) => {
                let stream = wic.CreateStream()?;
                stream.InitializeFromMemory(data)?;
                wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?
            }
        };
        let frame = decoder.GetFrame(0)?;
        let turn = turn(&frame);
        let mut source: IWICBitmapSource = frame.cast()?;
        let (mut w, mut h) = (0, 0);
        source.GetSize(&mut w, &mut h)?;
        if w.max(h) > limit {
            let factor = limit as f64 / w.max(h) as f64;
            let part = |v: u32| ((v as f64 * factor) as u32).max(1);
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(&source, part(w), part(h), WICBitmapInterpolationModeFant)?;
            source = scaler.cast()?;
        }
        if turn != WICBitmapTransformRotate0 {
            // Turning reads the picture in an order that decoders are slow at: from memory it is not.
            let whole = wic.CreateBitmapFromSource(&source, WICBitmapCacheOnLoad)?;
            let turner = wic.CreateBitmapFlipRotator()?;
            turner.Initialize(&whole, turn)?;
            source = turner.cast()?;
        }
        copy_pixels(wic, &source)
    }
}

/// How the camera was held, which photographs note down instead of turning the picture.
fn turn(frame: &IWICBitmapFrameDecode) -> WICBitmapTransformOptions {
    let read = || -> Result<u32> {
        unsafe {
            let mut value = PROPVARIANT::default();
            frame.GetMetadataQueryReader()?.GetMetadataByName(w!("System.Photo.Orientation"), &mut value)?;
            Ok(PropVariantToUInt32WithDefault(&value, 1))
        }
    };
    match read().unwrap_or(1) {
        3 => WICBitmapTransformRotate180,
        6 => WICBitmapTransformRotate90,
        8 => WICBitmapTransformRotate270,
        _ => WICBitmapTransformRotate0,
    }
}

/// A PNG file with those pixels, which have no transparency.
pub fn png(wic: &IWICImagingFactory, pixels: &Pixels) -> Result<Vec<u8>> {
    file(wic, pixels, None)
}

/// A JPG file with those pixels. `quality` goes from 0 to 1.
pub fn jpg(wic: &IWICImagingFactory, pixels: &Pixels, quality: f32) -> Result<Vec<u8>> {
    file(wic, pixels, Some(quality))
}

fn file(wic: &IWICImagingFactory, pixels: &Pixels, quality: Option<f32>) -> Result<Vec<u8>> {
    unsafe {
        let stream = windows::Win32::UI::Shell::SHCreateMemStream(None).ok_or(windows::core::Error::empty())?;
        let kind = if quality.is_some() { GUID_ContainerFormatJpeg } else { GUID_ContainerFormatPng };
        let encoder = wic.CreateEncoder(&kind, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let (mut frame, mut options) = (None, None);
        encoder.CreateNewFrame(&mut frame, &mut options)?;
        let frame = frame.ok_or(windows::core::Error::empty())?;
        if let (Some(quality), Some(options)) = (quality, &options) {
            let mut name: Vec<u16> = "ImageQuality".encode_utf16().chain([0]).collect();
            let property = PROPBAG2 { pstrName: PWSTR(name.as_mut_ptr()), ..Default::default() };
            options.Write(1, &property, &VARIANT::from(quality.clamp(0.0, 1.0)))?;
        }
        frame.Initialize(options.as_ref())?;
        frame.SetSize(pixels.width, pixels.height)?;
        // JPG has no room for the fourth byte, and says so by changing it; the source is adapted below.
        let mut format = if quality.is_some() { GUID_WICPixelFormat24bppBGR } else { GUID_WICPixelFormat32bppBGR };
        frame.SetPixelFormat(&mut format)?;
        let source = wic.CreateBitmapFromMemory(
            pixels.width, pixels.height, &GUID_WICPixelFormat32bppBGR, pixels.width * 4, &pixels.data,
        )?;
        frame.WriteSource(&source, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()?;
        let mut size = 0;
        stream.Seek(0, windows::Win32::System::Com::STREAM_SEEK_END, Some(&mut size))?;
        stream.Seek(0, windows::Win32::System::Com::STREAM_SEEK_SET, None)?;
        let mut data = vec![0u8; size as usize];
        stream.Read(data.as_mut_ptr().cast(), size as u32, None).ok()?;
        Ok(data)
    }
}

/// The same picture, square and with another side. It is only made smaller.
pub fn shrunk(wic: &IWICImagingFactory, pixels: Pixels, side: u32) -> Result<Pixels> {
    if pixels.width <= side {
        return Ok(pixels);
    }
    unsafe {
        let whole = wic.CreateBitmapFromMemory(pixels.width, pixels.height, &GUID_WICPixelFormat32bppPBGRA, pixels.width * 4, &pixels.data)?;
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&whole, side, side, WICBitmapInterpolationModeFant)?;
        copy_pixels(wic, &scaler.cast()?)
    }
}

/// Reads an icon without taking ownership of it.
pub fn pixels_from_icon(wic: &IWICImagingFactory, icon: HICON) -> Result<Pixels> {
    unsafe { copy_pixels(wic, &wic.CreateBitmapFromHICON(icon)?.cast()?) }
}

/// Reads a bitmap returned by the shell without taking ownership of it.
pub fn pixels_from_hbitmap(wic: &IWICImagingFactory, bitmap: HBITMAP) -> Result<Pixels> {
    unsafe {
        let mut info = BITMAP::default();
        GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some((&raw mut info).cast()));
        let read = |alpha| copy_pixels(wic, &wic.CreateBitmapFromHBITMAP(bitmap, Default::default(), alpha)?.cast()?);
        if info.bmBitsPixel != 32 {
            return read(WICBitmapIgnoreAlpha);
        }
        // Copied as is, because the format does not say how alpha is stored and handlers disagree.
        let pixels = read(WICBitmapUsePremultipliedAlpha)?;
        let mut parts = pixels.data.as_chunks::<4>().0.iter();
        if parts.clone().all(|p| p[3] == 0) {
            // Some thumbnail providers leave the alpha channel at zero.
            read(WICBitmapIgnoreAlpha)
        } else if parts.any(|p| p[..3].iter().any(|c| *c > p[3])) {
            // Impossible in premultiplied pixels: this is straight alpha, as icons usually are.
            read(WICBitmapUseAlpha)
        } else {
            Ok(pixels)
        }
    }
}

/// Icon or thumbnail of a shell item, at most `size` pixels wide and high.
pub fn shell_image(wic: &IWICImagingFactory, item: &IShellItemImageFactory, size: u32, icon_only: bool) -> Result<Pixels> {
    unsafe {
        let flags = if icon_only { SIIGBF_ICONONLY } else { SIIGBF_RESIZETOFIT };
        let bitmap = item.GetImage(SIZE { cx: size as i32, cy: size as i32 }, flags)?;
        let pixels = pixels_from_hbitmap(wic, bitmap);
        let _ = DeleteObject(bitmap.into());
        pixels
    }
}

pub struct Gfx {
    d2d: ID2D1Device,
    dxgi: IDXGIFactory2,
    dxgi_device: IDXGIDevice,
    dcomp: IDCompositionDevice,
    resources: ID2D1DeviceContext,
    pub dwrite: IDWriteFactory,
    pub wic: IWICImagingFactory,
    texts: Texts,
}

impl Gfx {
    pub fn new() -> Result<Self> {
        unsafe {
            let d3d = Self::create_d3d()?;
            let dxgi_device: IDXGIDevice = d3d.cast()?;
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = factory.CreateDevice(&dxgi_device)?;
            Ok(Self {
                resources: d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?,
                dxgi: dxgi_device.GetAdapter()?.GetParent()?,
                dcomp: DCompositionCreateDevice(&dxgi_device)?,
                dwrite: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                wic: wic_factory()?,
                texts: Texts::default(),
                d2d,
                dxgi_device,
            })
        }
    }

    unsafe fn create_d3d() -> Result<ID3D11Device> {
        let create = |driver| unsafe {
            let mut device = None;
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
            .map(|()| device.unwrap())
        };
        // WARP keeps the shell alive without a usable GPU driver.
        create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create(D3D_DRIVER_TYPE_WARP))
    }

    /// To compose pictures of other windows with drawings of its own.
    pub fn stage(&self) -> Result<IDCompositionDesktopDevice> {
        // DWM does not give its pictures to a device made from the one of Direct2D.
        unsafe { DCompositionCreateDevice3(&self.dxgi_device) }
    }

    /// A small image for a visual, from premultiplied pixels.
    pub fn still(&self, stage: &IDCompositionDesktopDevice, size: (u32, u32), pixels: &[u32]) -> Result<IDCompositionSurface> {
        assert_eq!(pixels.len(), (size.0 * size.1) as usize);
        unsafe {
            let surface = stage.CreateSurface(size.0, size.1, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED)?;
            let mut at = POINT::default();
            let place: IDXGISurface = surface.BeginDraw(None, &mut at)?;
            let draw = || -> Result<()> {
                let options = D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
                let target = self.resources.CreateBitmapFromDxgiSurface(&place, Some(&Self::bitmap_properties(options, D2D1_ALPHA_MODE_PREMULTIPLIED)))?;
                // The surface may be a part of a larger one.
                let there = D2D_RECT_U { left: at.x as u32, top: at.y as u32, right: at.x as u32 + size.0, bottom: at.y as u32 + size.1 };
                target.CopyFromMemory(Some(&there), pixels.as_ptr().cast(), size.0 * 4)
            };
            let drawn = draw();
            surface.EndDraw()?;
            drawn.map(|()| surface)
        }
    }

    fn bitmap_properties(options: D2D1_BITMAP_OPTIONS, alpha: D2D1_ALPHA_MODE) -> D2D1_BITMAP_PROPERTIES1 {
        D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: alpha },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: options,
            colorContext: ManuallyDrop::new(None),
        }
    }

    pub fn bitmap(&self, pixels: &Pixels) -> Result<Bitmap> {
        unsafe {
            self.resources.CreateBitmap(
                D2D_SIZE_U { width: pixels.width, height: pixels.height },
                Some(pixels.data.as_ptr().cast()),
                pixels.width * 4,
                &Self::bitmap_properties(D2D1_BITMAP_OPTIONS_NONE, D2D1_ALPHA_MODE_PREMULTIPLIED),
            )
        }
    }

    pub fn picture(&self, picture: &Picture) -> Result<Bitmap> {
        let limit = unsafe { self.resources.GetMaximumBitmapSize() };
        self.bitmap(&pixels_from_picture(&self.wic, picture, limit)?)
    }

    /// Renders into a new GPU bitmap.
    pub fn offscreen(&self, width: u32, height: u32, draw: impl FnOnce(&Canvas) -> Result<()>) -> Result<Bitmap> {
        unsafe {
            let dc = self.d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let target = dc.CreateBitmap(
                D2D_SIZE_U { width: width.max(1), height: height.max(1) },
                None,
                0,
                &Self::bitmap_properties(D2D1_BITMAP_OPTIONS_TARGET, D2D1_ALPHA_MODE_PREMULTIPLIED),
            )?;
            let brush = dc.CreateSolidColorBrush(&Color::rgba(0, 0, 0, 0).into(), None)?;
            dc.SetTarget(&target);
            paint(&dc, &brush, draw)?;
            dc.SetTarget(None);
            Ok(target)
        }
    }

    /// The pixels of a bitmap that was drawn.
    pub fn read(&self, bitmap: &Bitmap) -> Result<Pixels> {
        unsafe {
            let size = bitmap.GetPixelSize();
            let options = D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
            let copy = self.resources.CreateBitmap(size, None, 0, &Self::bitmap_properties(options, D2D1_ALPHA_MODE_PREMULTIPLIED))?;
            copy.CopyFromBitmap(None, bitmap, None)?;
            let map = copy.Map(D2D1_MAP_OPTIONS_READ)?;
            let row = size.width as usize * 4;
            let data = (0..size.height as usize).flat_map(|y| std::slice::from_raw_parts(map.bits.add(y * map.pitch as usize), row)).copied().collect();
            copy.Unmap()?;
            Ok(Pixels { width: size.width, height: size.height, data })
        }
    }

    /// The same bitmap, out of focus: `softness` in its own pixels.
    pub fn blurred(&self, bitmap: &Bitmap, scale: f32, softness: f32) -> Result<Bitmap> {
        let (w, h) = bitmap_size(bitmap);
        let (w, h) = ((w * scale).ceil().max(1.0), (h * scale).ceil().max(1.0));
        let small = self.offscreen(w as u32, h as u32, |c| {
            c.image(bitmap, rect(0.0, 0.0, w, h), 1.0);
            Ok(())
        })?;
        self.offscreen(w as u32, h as u32, |c| unsafe {
            let effect = c.dc.CreateEffect(&CLSID_D2D1GaussianBlur)?;
            effect.SetInput(0, &small, true);
            effect.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &softness.to_ne_bytes())?;
            // So that the edges do not fade away.
            effect.SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &D2D1_BORDER_MODE_HARD.0.to_ne_bytes())?;
            c.dc.DrawImage(&effect.GetOutput()?, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            Ok(())
        })
    }

    /// Name of the graphics card in use.
    pub fn adapter_name(&self) -> String {
        let read = || unsafe { Result::Ok(crate::win::from_wide(&self.dxgi_device.GetAdapter()?.GetDesc()?.Description)) };
        read().unwrap_or_default()
    }

    /// Names of the installed fonts, in alphabetical order.
    pub fn font_families(&self) -> Vec<String> {
        let read = || -> Result<Vec<String>> {
            unsafe {
                let mut fonts = None;
                self.dwrite.GetSystemFontCollection(&mut fonts, false)?;
                let Some(fonts) = fonts else { return Ok(Vec::new()) };
                let mut names = Vec::new();
                for i in 0..fonts.GetFontFamilyCount() {
                    let list = fonts.GetFontFamily(i)?.GetFamilyNames()?;
                    // Themes travel between languages, so they use the English name.
                    let (mut at, mut found) = (0, false.into());
                    list.FindLocaleName(w!("en-us"), &mut at, &mut found)?;
                    let at = if found.as_bool() { at } else { 0 };
                    let mut name = vec![0u16; list.GetStringLength(at)? as usize + 1];
                    list.GetString(at, &mut name)?;
                    names.push(crate::win::from_wide(&name));
                }
                names.sort_by_key(|n| n.to_lowercase());
                Ok(names)
            }
        };
        read().unwrap_or_default()
    }

    /// The font itself, to place its glyphs one by one. `None` when it is not installed.
    pub fn face(&self, family: &str, weight: DWRITE_FONT_WEIGHT, italic: bool) -> Option<IDWriteFontFace> {
        unsafe {
            let mut fonts = None;
            self.dwrite.GetSystemFontCollection(&mut fonts, false).ok()?;
            let fonts = fonts?;
            let (mut at, mut found) = (0, false.into());
            fonts.FindFamilyName(&HSTRING::from(family), &mut at, &mut found).ok()?;
            if !found.as_bool() {
                return None;
            }
            let style = if italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL };
            let font = fonts.GetFontFamily(at).ok()?.GetFirstMatchingFont(weight, DWRITE_FONT_STRETCH_NORMAL, style).ok()?;
            font.CreateFontFace().ok()
        }
    }

    /// Windows 10 lacks the fonts of Windows 11, but has the ones they come from, with the same symbols.
    fn installed<'a>(&self, family: &'a str) -> &'a str {
        let older = match family {
            "Segoe Fluent Icons" => "Segoe MDL2 Assets",
            name if name.starts_with("Segoe UI Variable") => "Segoe UI",
            _ => return family,
        };
        let there = crate::win::is_windows_11()
            || !crate::win::pretends_windows_10() && self.face(family, REGULAR, false).is_some();
        if there { family } else { older }
    }

    /// A single-line font: vertically centred, no wrapping, trimmed with an ellipsis.
    pub fn font(&self, family: &str, px: f32, weight: DWRITE_FONT_WEIGHT) -> Result<Font> {
        unsafe {
            // Some characters of Chinese and Japanese are the same, and each language draws them in its own way.
            let font = self.dwrite.CreateTextFormat(
                &HSTRING::from(self.installed(family)),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                px,
                &HSTRING::from(crate::i18n::tag()),
            )?;
            font.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            font.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            self.ellipsis(&font)?;
            Ok(font)
        }
    }

    fn ellipsis(&self, font: &Font) -> Result<()> {
        unsafe {
            let sign = self.dwrite.CreateEllipsisTrimmingSign(font)?;
            let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
            font.SetTrimming(&trimming, &sign)
        }
    }

    /// A font for a few lines: wraps, starts at the top, and says when there is more.
    pub fn note_font(&self, family: &str, px: f32, line: f32) -> Result<Font> {
        let font = self.reading_font(family, px, REGULAR, line / px)?;
        self.ellipsis(&font)?;
        Ok(font)
    }

    /// A font for reading: wraps, starts at the top, and leaves room between lines.
    pub fn reading_font(&self, family: &str, px: f32, weight: DWRITE_FONT_WEIGHT, spacing: f32) -> Result<Font> {
        let font = self.font(family, px, weight)?;
        unsafe {
            font.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)?;
            font.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            font.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, px * spacing, px * (spacing + 0.64) / 2.0)?;
            font.SetTrimming(&DWRITE_TRIMMING::default(), None)?;
        }
        Ok(font)
    }

    /// A centred, wrapping font for icon labels.
    pub fn label_font(&self, family: &str, px: f32) -> Result<Font> {
        let font = self.font(family, px, REGULAR)?;
        unsafe {
            font.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            font.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            font.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        }
        Ok(font)
    }

    /// For what is read: it goes on in the next line, from the left.
    pub fn paragraph_font(&self, family: &str, px: f32, weight: DWRITE_FONT_WEIGHT) -> Result<Font> {
        let font = self.font(family, px, weight)?;
        unsafe {
            font.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            font.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
        }
        Ok(font)
    }

    /// The same as [`Gfx::layout`] for a text that is drawn in each frame. Others may have the same one, so it cannot be
    /// changed afterwards.
    pub fn kept(&self, text: &str, font: &Font, max_width: f32, max_height: f32) -> Result<TextLayout> {
        self.texts.get(text, font, (max_width, max_height), || self.layout(text, font, max_width, max_height))
    }

    pub fn layout(&self, text: &str, font: &Font, max_width: f32, max_height: f32) -> Result<TextLayout> {
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        if wide == [SPARKLE] && !crate::win::is_windows_11() {
            wide = vec![ROBOT];
        }
        unsafe { self.dwrite.CreateTextLayout(&wide, font, max_width.max(0.0), max_height.max(0.0)) }
    }
}

/// The one symbol in use that Windows 10 does not have, and what stands for it there.
const SPARKLE: u16 = 0xF4A5;
const ROBOT: u16 = 0xE99A;

/// Width and height of the laid-out text.
pub fn measure(layout: &TextLayout) -> (f32, f32) {
    let mut m = DWRITE_TEXT_METRICS::default();
    let _ = unsafe { layout.GetMetrics(&mut m) };
    (m.widthIncludingTrailingWhitespace.ceil(), m.height.ceil())
}

unsafe fn paint(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    draw: impl FnOnce(&Canvas) -> Result<()>,
) -> Result<()> {
    unsafe {
        dc.BeginDraw();
        dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        dc.SetTransform(&Matrix3x2::identity());
        dc.Clear(None);
        // EndDraw must run even when drawing failed, or the context stays unusable.
        let drawn = draw(&Canvas { dc, brush });
        dc.EndDraw(None, None).and(drawn)
    }
}

/// A window's swap chain and drawing context.
pub struct Surface {
    dc: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    swap: IDXGISwapChain1,
    pace: Pace,
    alpha: D2D1_ALPHA_MODE,
    _shown: Option<(IDCompositionTarget, IDCompositionVisual)>,
}

impl Surface {
    /// The window needs `WS_EX_NOREDIRECTIONBITMAP`.
    pub fn new(gfx: &Gfx, hwnd: HWND, width: u32, height: u32, transparent: bool) -> Result<Self> {
        let mut surface = Self::detached(gfx, width, height, transparent)?;
        unsafe {
            let target = gfx.dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = gfx.dcomp.CreateVisual()?;
            visual.SetContent(&surface.swap)?;
            target.SetRoot(&visual)?;
            gfx.dcomp.Commit()?;
            surface._shown = Some((target, visual));
        }
        Ok(surface)
    }

    /// What to give to a visual of another tree, to be seen in it.
    pub fn content(&self) -> &IDXGISwapChain1 {
        &self.swap
    }

    /// One that is not in any window yet.
    pub fn detached(gfx: &Gfx, width: u32, height: u32, transparent: bool) -> Result<Self> {
        unsafe {
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width.max(1),
                Height: height.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: if transparent { DXGI_ALPHA_MODE_PREMULTIPLIED } else { DXGI_ALPHA_MODE_IGNORE },
                Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
                ..Default::default()
            };
            let swap = gfx.dxgi.CreateSwapChainForComposition(&gfx.dxgi_device, &desc, None)?;
            let dc = gfx.d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let surface = Self {
                brush: dc.CreateSolidColorBrush(&Color::rgba(0, 0, 0, 0).into(), None)?,
                alpha: if transparent { D2D1_ALPHA_MODE_PREMULTIPLIED } else { D2D1_ALPHA_MODE_IGNORE },
                dc,
                pace: Pace::new(&swap)?,
                swap,
                _shown: None,
            };
            surface.bind()?;
            Ok(surface)
        }
    }

    unsafe fn bind(&self) -> Result<()> {
        unsafe {
            let buffer: IDXGISurface = self.swap.GetBuffer(0)?;
            let options = D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
            let target =
                self.dc.CreateBitmapFromDxgiSurface(&buffer, Some(&Gfx::bitmap_properties(options, self.alpha)))?;
            self.dc.SetTarget(&target);
            Ok(())
        }
    }

    pub fn resize(&self, width: u32, height: u32) -> Result<()> {
        unsafe {
            self.dc.SetTarget(None);
            self.pace.resize();
            self.swap.ResizeBuffers(0, width.max(1), height.max(1), DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT)?;
            self.bind()
        }
    }

    pub fn draw(&self, draw: impl FnOnce(&Canvas) -> Result<()>) -> Result<()> {
        self.pace.begin();
        unsafe {
            paint(&self.dc, &self.brush, draw)?;
            self.swap.Present(1, DXGI_PRESENT(0)).ok()?;
        }
        self.pace.end();
        Ok(())
    }

    /// Whether this computer needs more than a frame to draw one, as far as it has been seen.
    pub fn draws_ahead(&self) -> bool {
        self.pace.is_ahead()
    }

    /// Without waiting for the screen, for who already keeps its pace in another way.
    pub fn draw_at_once(&self, draw: impl FnOnce(&Canvas) -> Result<()>) -> Result<()> {
        unsafe {
            paint(&self.dc, &self.brush, draw)?;
            self.swap.Present(0, DXGI_PRESENT(0)).ok()?;
        }
        self.pace.skip();
        Ok(())
    }
}

/// What is in a window that is still most of the time, however large it is. Windows keeps it, so only what changes is
/// drawn. A [`Surface`] as large as the screen is for Windows and for the graphics driver like the one of a game, with
/// all they do for games when it is in front: the pointer stuttered with each click on the desktop.
pub struct Still {
    dc: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    dcomp: IDCompositionDevice,
    surface: IDCompositionSurface,
    size: (i32, i32),
    alpha: D2D1_ALPHA_MODE,
    begun: Cell<bool>,
    _target: IDCompositionTarget,
    /// What it is seen through, and what is seen, which can be moved.
    frame: IDCompositionVisual,
    content: IDCompositionVisual,
    /// How much of it is seen while it moves.
    fades: IDCompositionEffectGroup,
    /// Its movement, and when it began in the time of Windows.
    course: Cell<Option<(Course, i64)>>,
}

impl Still {
    /// The window needs `WS_EX_NOREDIRECTIONBITMAP`. When it is not transparent, nothing of what is behind it is seen,
    /// and it stays under the windows that are inside.
    pub fn new(gfx: &Gfx, hwnd: HWND, width: u32, height: u32, transparent: bool) -> Result<Self> {
        unsafe {
            let (width, height) = (width.max(1), height.max(1));
            let mode = if transparent { DXGI_ALPHA_MODE_PREMULTIPLIED } else { DXGI_ALPHA_MODE_IGNORE };
            let surface = gfx.dcomp.CreateSurface(width, height, DXGI_FORMAT_B8G8R8A8_UNORM, mode)?;
            let target = gfx.dcomp.CreateTargetForHwnd(hwnd, transparent)?;
            let (frame, content) = (gfx.dcomp.CreateVisual()?, gfx.dcomp.CreateVisual()?);
            content.SetContent(&surface)?;
            frame.AddVisual(&content, false, None)?;
            target.SetRoot(&frame)?;
            let dc = gfx.d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            Ok(Self {
                brush: dc.CreateSolidColorBrush(&Color::rgba(0, 0, 0, 0).into(), None)?,
                dc,
                dcomp: gfx.dcomp.clone(),
                surface,
                size: (width as i32, height as i32),
                alpha: if transparent { D2D1_ALPHA_MODE_PREMULTIPLIED } else { D2D1_ALPHA_MODE_IGNORE },
                begun: Cell::new(false),
                _target: target,
                frame,
                content,
                fades: gfx.dcomp.CreateEffectGroup()?,
                course: Cell::default(),
            })
        }
    }

    /// Moves all that is in it that far to the right, without drawing it again: Windows does it on its own. It leaves
    /// from where it is at that moment, or from `from`, and ends when it is that near of its goal. It fades on its way:
    /// nothing is seen of it from `gone` on, nor out of `within`. Returns the seconds it takes.
    pub fn slide(&self, from: Option<f32>, goal: f32, near: f32, pull: f32, gone: f32, within: &RECT) -> Result<f32> {
        unsafe {
            let time = self.dcomp.GetFrameStatistics()?;
            let begins = time.nextEstimatedFrameTime.max(time.currentTime);
            let now = match (from, self.course.get()) {
                (Some(x), _) => Spring::at(x),
                (None, Some((course, begun))) => course.after((begins - begun) as f32 / time.timeFrequency as f32),
                (None, None) => Spring::default(),
            };
            let course = Course::new(now, goal, pull);
            let lasts = course.lasts(near.max(0.5));
            if lasts == 0.0 {
                self.put(goal, Some(within))?;
                return Ok(0.0);
            }
            let (motion, fading) = (self.dcomp.CreateAnimation()?, self.dcomp.CreateAnimation()?);
            let much = |x: f32| if gone == 0.0 { 1.0 } else { (1.0 - x / gone).clamp(0.0, 1.0) };
            for animation in [&motion, &fading] {
                animation.SetAbsoluteBeginTime(begins)?;
            }
            for piece in course.pieces(lasts) {
                let [a, b, c, d] = piece.cubic;
                motion.AddCubic(piece.since as f64, a, b, c, d)?;
                // Straight from one to the next: they are only two frames long.
                let (from, to) = (much(a), much(course.after(piece.since + PIECE).value));
                fading.AddCubic(piece.since as f64, from, (to - from) / PIECE, 0.0, 0.0)?;
            }
            motion.End(lasts as f64, goal)?;
            fading.End(lasts as f64, much(goal))?;
            self.see_through(Some(within))?;
            self.content.SetOffsetX(&motion)?;
            self.fades.SetOpacity(&fading)?;
            self.content.SetEffect(&self.fades)?;
            self.course.set(Some((course, begins)));
            self.dcomp.Commit()?;
            Ok(lasts)
        }
    }

    /// Leaves all that is in it that far to the right, at once.
    pub fn put(&self, x: f32, within: Option<&RECT>) -> Result<()> {
        self.course.set(Some((Course::new(Spring::at(x), x, 1.0), 0)));
        unsafe {
            self.see_through(within)?;
            self.content.SetOffsetX2(x)?;
            self.content.SetEffect(None)?;
            self.dcomp.Commit()
        }
    }

    unsafe fn see_through(&self, within: Option<&RECT>) -> Result<()> {
        let r = match within {
            Some(r) => RectF { left: r.left as f32, top: r.top as f32, right: r.right as f32, bottom: r.bottom as f32 },
            None => rect(0.0, 0.0, self.size.0 as f32, self.size.1 as f32),
        };
        unsafe { self.frame.SetClip2(&r) }
    }

    /// Draws again what is in `area`, and everything the first time. Whoever draws may draw it all: the rest is left as
    /// it is.
    pub fn draw(&self, area: &RECT, draw: impl FnOnce(&Canvas) -> Result<()>) -> Result<()> {
        let whole = RECT { left: 0, top: 0, right: self.size.0, bottom: self.size.1 };
        // Windows does not take a part of what has nothing yet.
        let area = if self.begun.get() { area } else { &whole };
        let area = RECT { left: area.left.max(0), top: area.top.max(0), right: area.right.min(self.size.0), bottom: area.bottom.min(self.size.1) };
        if area.right <= area.left || area.bottom <= area.top {
            return Ok(());
        }
        unsafe {
            // Windows lends a piece of something larger, where the area begins at `at`.
            let mut at = POINT::default();
            let piece: IDXGISurface = self.surface.BeginDraw(Some(&area), &mut at)?;
            let options = D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
            let drawn = self.dc.CreateBitmapFromDxgiSurface(&piece, Some(&Gfx::bitmap_properties(options, self.alpha))).and_then(|target| {
                self.dc.SetTarget(&target);
                self.dc.BeginDraw();
                self.dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                let mut place = Matrix3x2::identity();
                (place.m31, place.m32) = ((at.x - area.left) as f32, (at.y - area.top) as f32);
                self.dc.SetTransform(&place);
                let clip = RectF { left: area.left as f32, top: area.top as f32, right: area.right as f32, bottom: area.bottom as f32 };
                self.dc.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
                if self.alpha == D2D1_ALPHA_MODE_PREMULTIPLIED {
                    self.dc.Clear(None);
                }
                let drawn = draw(&Canvas { dc: &self.dc, brush: &self.brush });
                self.dc.PopAxisAlignedClip();
                self.dc.EndDraw(None, None).and(drawn)
            });
            self.dc.SetTarget(None);
            // What was lent has to be given back even when drawing failed.
            self.surface.EndDraw().and(drawn)?;
            self.begun.set(true);
            self.dcomp.Commit()
        }
    }
}

pub struct Canvas<'a> {
    pub dc: &'a ID2D1DeviceContext,
    brush: &'a ID2D1SolidColorBrush,
}

impl Canvas<'_> {
    /// To draw what is not here.
    pub fn brush(&self, color: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&color.into()) };
        self.brush
    }

    pub fn fill(&self, r: RectF, color: Color) {
        unsafe { self.dc.FillRectangle(&r, self.brush(color)) };
    }

    pub fn line(&self, from: (f32, f32), to: (f32, f32), width: f32, color: Color) {
        let point = |(x, y)| Vector2 { x, y };
        unsafe { self.dc.DrawLine(point(from), point(to), self.brush(color), width, None) };
    }

    /// A line through some points, from left to right, with the space down to `floor` filled with a colour that
    /// fades away.
    pub fn curve(&self, points: &[(f32, f32)], floor: f32, width: f32, line: Color, below: Color) {
        let [first, rest @ ..] = points else { return };
        let point = |(x, y): (f32, f32)| Vector2 { x, y };
        let draw = || -> Result<()> {
            unsafe {
                let factory = self.dc.GetFactory()?;
                let trace = |closed: bool| -> Result<ID2D1PathGeometry> {
                    let shape = factory.CreatePathGeometry()?;
                    let sink = shape.Open()?;
                    let begin = if closed { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW };
                    sink.BeginFigure(point(if closed { (first.0, floor) } else { *first }), begin);
                    if closed {
                        sink.AddLine(point(*first));
                    }
                    let mut from = *first;
                    for to in rest {
                        // Smooth, and never past the values themselves.
                        let middle = (from.0 + to.0) / 2.0;
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: point((middle, from.1)), point2: point((middle, to.1)), point3: point(*to) });
                        from = *to;
                    }
                    if closed {
                        sink.AddLine(point((from.0, floor)));
                    }
                    sink.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
                    sink.Close()?;
                    Ok(shape)
                };
                if below.a > 0.0 {
                    let top = points.iter().map(|p| p.1).fold(floor, f32::min);
                    let stops = [
                        D2D1_GRADIENT_STOP { position: 0.0, color: below.into() },
                        D2D1_GRADIENT_STOP { position: 1.0, color: below.faded(0.12).into() },
                    ];
                    let stops = self.dc.CreateGradientStopCollection(
                        &stops, D2D1_COLOR_SPACE_SRGB, D2D1_COLOR_SPACE_SRGB, D2D1_BUFFER_PRECISION_8BPC_UNORM,
                        D2D1_EXTEND_MODE_CLAMP, D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
                    )?;
                    let ends = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: point((0.0, top)), endPoint: point((0.0, floor.max(top + 1.0))) };
                    let brush = self.dc.CreateLinearGradientBrush(&ends, None, &stops)?;
                    self.dc.FillGeometry(&trace(true)?, &brush, None);
                }
                self.dc.DrawGeometry(&trace(false)?, self.brush(line), width, None);
                Ok(())
            }
        };
        if let Err(e) = draw() {
            crate::log!("curve: {e}");
        }
    }

    /// Draws glyphs of a font at fixed distances, from the start of their baseline.
    pub fn glyphs(&self, face: &IDWriteFontFace, size: f32, glyphs: &[u16], advances: &[f32], (x, y): (f32, f32), color: Color) {
        let run = DWRITE_GLYPH_RUN {
            fontFace: std::mem::ManuallyDrop::new(Some(face.clone())),
            fontEmSize: size,
            glyphCount: glyphs.len() as u32,
            glyphIndices: glyphs.as_ptr(),
            glyphAdvances: advances.as_ptr(),
            ..Default::default()
        };
        unsafe {
            self.dc.DrawGlyphRun(Vector2 { x, y }, &run, None, self.brush(color), DWRITE_MEASURING_MODE_NATURAL);
            drop(std::mem::ManuallyDrop::into_inner(run.fontFace));
        }
    }

    pub fn fill_round(&self, r: RectF, radius: f32, color: Color) {
        let shape = D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius };
        unsafe { self.dc.FillRoundedRectangle(&shape, self.brush(color)) };
    }

    /// Strokes inside `r`, so the border never spills out of it.
    pub fn stroke_round(&self, r: RectF, radius: f32, width: f32, color: Color) {
        let i = width / 2.0;
        let inner = RectF { left: r.left + i, top: r.top + i, right: r.right - i, bottom: r.bottom - i };
        let shape = D2D1_ROUNDED_RECT { rect: inner, radiusX: radius - i, radiusY: radius - i };
        unsafe { self.dc.DrawRoundedRectangle(&shape, self.brush(color), width, None) };
    }

    pub fn text(&self, layout: &TextLayout, x: f32, y: f32, color: Color) {
        unsafe {
            self.dc.DrawTextLayout(
                Vector2 { x, y },
                layout,
                self.brush(color),
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            )
        };
    }

    /// A short text, or a symbol, in the middle of a place.
    pub fn text_centred(&self, gfx: &Gfx, text: &str, font: &Font, r: RectF, color: Color) {
        if let Ok(layout) = gfx.kept(text, font, (r.right - r.left).max(1.0) + 40.0, r.bottom - r.top) {
            self.text(&layout, (r.left + (r.right - r.left - measure(&layout).0) / 2.0).round(), r.top.round(), color);
        }
    }

    pub fn image(&self, bitmap: &Bitmap, dest: RectF, opacity: f32) {
        unsafe {
            self.dc.DrawBitmap(
                bitmap,
                Some(&dest),
                opacity,
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                None,
                None,
            )
        };
    }

    /// The same with round corners.
    pub fn image_round(&self, bitmap: &Bitmap, dest: RectF, radius: f32) {
        let (w, h) = bitmap_size(bitmap);
        self.image_part(bitmap, rect(0.0, 0.0, w, h), dest, radius, false);
    }

    /// A part of an image, with round corners and maybe as in a mirror.
    pub fn image_part(&self, bitmap: &Bitmap, part: RectF, dest: RectF, radius: f32, mirrored: bool) {
        let (across, down) = ((dest.right - dest.left) / (part.right - part.left).max(1.0), (dest.bottom - dest.top) / (part.bottom - part.top).max(1.0));
        let look = D2D1_BITMAP_BRUSH_PROPERTIES1 {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
        };
        let (m11, m31) = if mirrored { (-across, dest.right + part.left * across) } else { (across, dest.left - part.left * across) };
        unsafe {
            let Ok(brush) = self.dc.CreateBitmapBrush(bitmap, Some(&look), None) else { return self.image(bitmap, dest, 1.0) };
            brush.SetTransform(&Matrix3x2 { m11, m12: 0.0, m21: 0.0, m22: down, m31, m32: dest.top - part.top * down });
            self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: dest, radiusX: radius, radiusY: radius }, &brush);
        }
    }

    /// Draws at native size without filtering.
    pub fn blit(&self, bitmap: &Bitmap, x: f32, y: f32) {
        let (w, h) = bitmap_size(bitmap);
        unsafe {
            self.dc.DrawBitmap(
                bitmap,
                Some(&rect(x, y, w, h)),
                1.0,
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                None,
                None,
            )
        };
    }

    pub fn clipped(&self, r: RectF, draw: impl FnOnce()) {
        unsafe {
            self.dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED);
            draw();
            self.dc.PopAxisAlignedClip();
        }
    }
}

pub fn bitmap_size(bitmap: &Bitmap) -> (f32, f32) {
    let size = unsafe { bitmap.GetPixelSize() };
    (size.width as f32, size.height as f32)
}
