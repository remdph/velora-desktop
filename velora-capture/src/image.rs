//! The frames of a recording: what a part of the screen shows, with the pointer on it, as an encoder wants them.
//!
//! Everything happens on the graphics card, from Windows handing over the screen to the conversion of the colours, and
//! only the result comes down to memory. Where that is not possible it is done with GDI, which is slower.

use crate::grab;
use std::mem::ManuallyDrop;
use std::time::Instant;
use velora_core::gfx::{Pixels, RectF, rect};
use velora_core::log;
use velora_core::record::{Frames, Layout, Plan, even};
use velora_core::win::{height, key_down, overlap, width};
use windows::Win32::Foundation::{HMODULE, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LBUTTON, VK_RBUTTON};
use windows::core::{Interface, Result};
use windows_numerics::Vector2;

/// A monitor Windows hands over.
struct Output {
    output: IDXGIOutput1,
    rect: RECT,
    copy: Option<IDXGIOutputDuplication>,
    /// When to ask for it again, after losing it.
    again: Instant,
}

enum Source {
    Outputs(Vec<Output>),
    /// Copied with GDI.
    Slow,
}

struct Pointer {
    handle: isize,
    bitmap: ID2D1Bitmap1,
    size: (f32, f32),
    hot: POINT,
}

struct Converter {
    context: ID3D11VideoContext,
    processor: ID3D11VideoProcessor,
    from: ID3D11VideoProcessorInputView,
    to: ID3D11VideoProcessorOutputView,
    result: ID3D11Texture2D,
}

pub struct Options {
    pub pointer: bool,
    pub clicks: bool,
}

pub struct Image {
    area: RECT,
    size: (u32, u32),
    options: Options,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    source: Source,
    /// The area as it is, and as it goes to the video.
    screen: ID3D11Texture2D,
    screen_bitmap: ID2D1Bitmap1,
    mixed: ID3D11Texture2D,
    dc: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    converter: Option<Converter>,
    staging: ID3D11Texture2D,
    pointer: Option<Pointer>,
    /// Where the pointer was in the last frame, what it looked like, and how strong the mark of a click was.
    last: Option<(isize, POINT, u32)>,
    click: f32,
}

/// One for each quarter of a frame.
const SAMPLES: [[f32; 3]; 4] = [[1.0, 0.0, 0.0], [0.0, 0.8, 0.2], [0.1, 0.2, 1.0], [1.0, 1.0, 1.0]];

/// A colour as high definition video keeps it.
fn video_colour([r, g, b]: [f32; 3]) -> [f32; 3] {
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    [16.0 + 219.0 * y, 128.0 + 224.0 * (b - y) / 1.8556, 128.0 + 224.0 * (r - y) / 1.5748]
}

/// Whether a frame in NV12 has the samples in their quarters.
fn are_right(frame: &[u8], (w, h): (u32, u32)) -> bool {
    let (w, h) = (w as usize, h as usize);
    SAMPLES.into_iter().enumerate().all(|(i, sample)| {
        let (x, y) = (w / 4 + i % 2 * (w / 2), h / 4 + i / 2 * (h / 2));
        let colour = w * h + y / 2 * w + x / 2 * 2;
        let found = [y * w + x, colour, colour + 1].map(|at| frame.get(at).copied().unwrap_or(0) as f32);
        found.iter().zip(video_colour(sample)).all(|(a, b)| (a - b).abs() < 9.0)
    })
}

fn texture(device: &ID3D11Device, (w, h): (u32, u32), format: DXGI_FORMAT, bind: D3D11_BIND_FLAG, read: bool) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: if read { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
        BindFlags: bind.0 as u32,
        CPUAccessFlags: if read { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
        MiscFlags: 0,
    };
    let mut made = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut made))? };
    made.ok_or(windows::core::Error::empty())
}

fn device_on(adapter: Option<&IDXGIAdapter1>) -> Result<ID3D11Device> {
    let mut device = None;
    let kind = if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_WARP };
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
    let adapter: Option<IDXGIAdapter> = adapter.map(|a| a.cast()).transpose()?;
    // Not every card says it can work with video.
    [flags, D3D11_CREATE_DEVICE_BGRA_SUPPORT].into_iter().map(|flags| unsafe {
        D3D11CreateDevice(adapter.as_ref(), kind, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut device), None, None)
    }).find(|r| r.is_ok()).unwrap_or(Err(windows::core::Error::empty()))?;
    device.ok_or(windows::core::Error::empty())
}

/// The monitors under an area, when a single card has them all and none is turned.
fn outputs(area: &RECT) -> Option<(IDXGIAdapter1, Vec<Output>)> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut found: Option<(IDXGIAdapter1, Vec<Output>)> = None;
        for a in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(a) else { break };
            let mut mine = Vec::new();
            for o in 0.. {
                let Ok(output) = adapter.EnumOutputs(o) else { break };
                let Ok(desc) = output.GetDesc() else { continue };
                if !desc.AttachedToDesktop.as_bool() || !overlap(&desc.DesktopCoordinates, area) {
                    continue;
                }
                if !matches!(desc.Rotation, DXGI_MODE_ROTATION_IDENTITY | DXGI_MODE_ROTATION_UNSPECIFIED) {
                    return None;
                }
                mine.push(Output { output: output.cast().ok()?, rect: desc.DesktopCoordinates, copy: None, again: Instant::now() });
            }
            if !mine.is_empty() {
                if found.is_some() {
                    return None;
                }
                found = Some((adapter, mine));
            }
        }
        found
    }
}

impl Image {
    pub fn open(area: RECT, size: (u32, u32), options: Options) -> Result<Self> {
        let area = even(&area);
        // To see how it goes without the fast way.
        let slow = cfg!(debug_assertions) && std::env::var_os("VELORA_SLOW_CAPTURE").is_some();
        let fast = outputs(&area).filter(|_| !slow).and_then(|(adapter, mut outputs)| {
            let device = device_on(Some(&adapter)).ok()?;
            for output in &mut outputs {
                match unsafe { output.output.DuplicateOutput(&device) } {
                    Ok(copy) => output.copy = Some(copy),
                    Err(e) => {
                        log!("capture: {e}");
                        return None;
                    }
                }
            }
            Some((device, Source::Outputs(outputs)))
        });
        let (device, source) = match fast {
            Some(fast) => fast,
            None => {
                log!("capture: with GDI");
                let any = unsafe { CreateDXGIFactory1::<IDXGIFactory1>()?.EnumAdapters1(0) }.ok();
                (device_on(any.as_ref()).or_else(|_| device_on(None))?, Source::Slow)
            }
        };
        unsafe {
            let context = device.GetImmediateContext()?;
            let from = (width(&area) as u32, height(&area) as u32);
            let bind = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
            let screen = texture(&device, from, DXGI_FORMAT_B8G8R8A8_UNORM, bind, false)?;
            let mixed = texture(&device, size, DXGI_FORMAT_B8G8R8A8_UNORM, bind, false)?;
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dc = factory.CreateDevice(&device.cast::<IDXGIDevice>()?)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let look = |options| D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: options,
                colorContext: ManuallyDrop::new(None),
            };
            let screen_bitmap = dc.CreateBitmapFromDxgiSurface(&screen.cast::<IDXGISurface>()?, Some(&look(D2D1_BITMAP_OPTIONS_NONE)))?;
            let target = dc.CreateBitmapFromDxgiSurface(&mixed.cast::<IDXGISurface>()?, Some(&look(D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW)))?;
            dc.SetTarget(&target);
            let brush = dc.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
            let converter = Self::converter(&device, &context, &mixed, size).inspect_err(|e| log!("capture: no conversion on the card: {e}")).ok();
            let format = if converter.is_some() { DXGI_FORMAT_NV12 } else { DXGI_FORMAT_B8G8R8A8_UNORM };
            let staging = texture(&device, size, format, D3D11_BIND_FLAG(0), true)?;
            let mut image = Self {
                area,
                size,
                options,
                context,
                source,
                screen,
                screen_bitmap,
                mixed,
                dc,
                brush,
                converter,
                staging,
                pointer: None,
                last: None,
                click: 0.0,
                device,
            };
            if image.converter.is_some() && !image.tells_colours() {
                // That of a virtual machine, for one, says that it can and then mixes them up.
                log!("capture: the card changes the colours, ffmpeg will convert them");
                image.converter = None;
                image.staging = texture(&image.device, size, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_FLAG(0), true)?;
            }
            Ok(image)
        }
    }

    /// Whether some colours come out of the card as they should.
    fn tells_colours(&self) -> bool {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let mut frame = Vec::new();
        let mut run = || -> Result<()> {
            unsafe {
                self.dc.BeginDraw();
                for (i, [r, g, b]) in SAMPLES.into_iter().enumerate() {
                    self.brush.SetColor(&D2D1_COLOR_F { r, g, b, a: 1.0 });
                    let (x, y) = ((i % 2) as f32 * w / 2.0, (i / 2) as f32 * h / 2.0);
                    self.dc.FillRectangle(&rect(x, y, w / 2.0, h / 2.0), &self.brush);
                }
                self.dc.EndDraw(None, None)?;
            }
            self.bring_down(&mut frame)
        };
        run().inspect_err(|e| log!("capture: trying the colours: {e}")).is_ok() && are_right(&frame, self.size)
    }

    fn converter(device: &ID3D11Device, context: &ID3D11DeviceContext, from: &ID3D11Texture2D, (w, h): (u32, u32)) -> Result<Converter> {
        unsafe {
            let video: ID3D11VideoDevice = device.cast()?;
            let context: ID3D11VideoContext = context.cast()?;
            let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
            let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: rate,
                InputWidth: w,
                InputHeight: h,
                OutputFrameRate: rate,
                OutputWidth: w,
                OutputHeight: h,
                Usage: D3D11_VIDEO_USAGE_OPTIMAL_QUALITY,
            };
            let kinds = video.CreateVideoProcessorEnumerator(&desc)?;
            let processor = video.CreateVideoProcessor(&kinds, 0)?;
            let result = texture(device, (w, h), DXGI_FORMAT_NV12, D3D11_BIND_RENDER_TARGET, false)?;
            let mut input = None;
            let look = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default() };
            video.CreateVideoProcessorInputView(from, &kinds, &look, Some(&mut input))?;
            let mut output = None;
            let look = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, ..Default::default() };
            video.CreateVideoProcessorOutputView(&result, &kinds, &look, Some(&mut output))?;
            // The colours of a screen, to those of high definition video. Nothing is to be "improved" on the way.
            context.VideoProcessorSetStreamColorSpace(&processor, 0, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 });
            context.VideoProcessorSetOutputColorSpace(&processor, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 1 << 2 | 1 << 4 });
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            context.VideoProcessorSetStreamFrameFormat(&processor, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            let missing = windows::core::Error::empty;
            Ok(Converter { context, processor, from: input.ok_or_else(missing)?, to: output.ok_or_else(missing)?, result })
        }
    }

    /// Brings what changed on the screen. Returns whether anything did.
    fn look(&mut self) -> Result<bool> {
        let first = self.last.is_none();
        let area = self.area;
        let mut changed = false;
        match &mut self.source {
            Source::Slow => {
                let now = grab::screen(&area, false)?;
                unsafe { self.context.UpdateSubresource(&self.screen, 0, None, now.data.as_ptr().cast(), now.width * 4, 0) };
                changed = true;
            }
            Source::Outputs(outputs) => {
                for o in outputs {
                    if o.copy.is_none() && Instant::now() >= o.again {
                        // The resolution changed, or Windows asked for permission on a screen of its own.
                        o.copy = unsafe { o.output.DuplicateOutput(&self.device) }.ok();
                        o.again = Instant::now() + std::time::Duration::from_millis(250);
                    }
                    let Some(copy) = &o.copy else { continue };
                    let (mut info, mut resource) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
                    // The first picture is worth waiting for.
                    let taken = unsafe { copy.AcquireNextFrame(if first { 400 } else { 0 }, &mut info, &mut resource) };
                    match taken {
                        Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => continue,
                        Err(_) => {
                            o.copy = None;
                            continue;
                        }
                        Ok(()) => {}
                    }
                    if (info.LastPresentTime != 0 || first)
                        && let Some(frame) = resource.and_then(|r: IDXGIResource| r.cast::<ID3D11Texture2D>().ok())
                    {
                        let part = RECT {
                            left: area.left.max(o.rect.left),
                            top: area.top.max(o.rect.top),
                            right: area.right.min(o.rect.right),
                            bottom: area.bottom.min(o.rect.bottom),
                        };
                        let from = D3D11_BOX {
                            left: (part.left - o.rect.left) as u32,
                            top: (part.top - o.rect.top) as u32,
                            front: 0,
                            right: (part.right - o.rect.left) as u32,
                            bottom: (part.bottom - o.rect.top) as u32,
                            back: 1,
                        };
                        let to = ((part.left - area.left) as u32, (part.top - area.top) as u32);
                        unsafe { self.context.CopySubresourceRegion(&self.screen, 0, to.0, to.1, 0, &frame, 0, Some(&from)) };
                        changed = true;
                    }
                    let _ = unsafe { copy.ReleaseFrame() };
                }
            }
        }
        Ok(changed)
    }

    /// The pointer ready to be painted, made again only when it changes.
    fn take_pointer(&mut self, cursor: windows::Win32::UI::WindowsAndMessaging::HCURSOR) {
        let handle = cursor.0 as isize;
        if self.pointer.as_ref().is_some_and(|p| p.handle == handle) {
            return;
        }
        let make = |(Pixels { width, height, data }, hot): (Pixels, POINT)| {
            let look = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                colorContext: ManuallyDrop::new(None),
            };
            let bitmap = unsafe { self.dc.CreateBitmap(D2D_SIZE_U { width, height }, Some(data.as_ptr().cast()), width * 4, &look) }.ok()?;
            Some(Pointer { handle, bitmap, size: (width as f32, height as f32), hot })
        };
        self.pointer = grab::pointer(cursor).and_then(make);
    }

    /// The next frame. `false` when it is the same as the last one. `elapsed` is what passed since then, in seconds.
    fn take(&mut self, frame: &mut Vec<u8>, elapsed: f32) -> Result<bool> {
        let changed = self.look()?;
        let shown = grab::shown_pointer().filter(|_| self.options.pointer || self.options.clicks);
        if let Some((cursor, _)) = shown {
            self.take_pointer(cursor);
        }
        let down = self.options.clicks && (key_down(VK_LBUTTON.0) || key_down(VK_RBUTTON.0));
        self.click = if down { 1.0 } else { (self.click - elapsed * 4.0).max(0.0) };
        let now = shown.map_or((0, POINT::default()), |(c, p)| (c.0 as isize, p));
        let state = (now.0, now.1, (self.click * 100.0) as u32);
        if !changed && self.last == Some(state) {
            return Ok(false);
        }
        self.last = Some(state);
        self.mix(shown.map(|(_, p)| p))?;
        self.bring_down(frame)?;
        Ok(true)
    }

    fn mix(&self, pointer: Option<POINT>) -> Result<()> {
        let from = (width(&self.area) as f32, height(&self.area) as f32);
        let zoom = self.size.0 as f32 / from.0;
        unsafe {
            self.dc.BeginDraw();
            let all = rect(0.0, 0.0, self.size.0 as f32, self.size.1 as f32);
            let filter = if zoom == 1.0 { D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR } else { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC };
            self.dc.DrawBitmap(&self.screen_bitmap, Some(&all), 1.0, filter, None, None);
            if let (Some(at), Some(p)) = (pointer, &self.pointer) {
                let (x, y) = ((at.x - self.area.left) as f32, (at.y - self.area.top) as f32);
                if self.click > 0.0 {
                    let radius = (p.size.1 * 0.75).max(18.0) * zoom * (1.25 - 0.25 * self.click);
                    let shape = D2D1_ELLIPSE { point: Vector2 { x: x * zoom, y: y * zoom }, radiusX: radius, radiusY: radius };
                    self.brush.SetColor(&D2D1_COLOR_F { r: 1.0, g: 0.78, b: 0.1, a: 0.42 * self.click });
                    self.dc.FillEllipse(&shape, &self.brush);
                    self.brush.SetColor(&D2D1_COLOR_F { r: 1.0, g: 0.62, b: 0.0, a: 0.8 * self.click });
                    self.dc.DrawEllipse(&shape, &self.brush, 2.0 * zoom.max(0.5), None);
                }
                if self.options.pointer {
                    let (left, top) = ((x - p.hot.x as f32) * zoom, (y - p.hot.y as f32) * zoom);
                    let place: RectF = rect(left, top, p.size.0 * zoom, p.size.1 * zoom);
                    self.dc.DrawBitmap(&p.bitmap, Some(&place), 1.0, filter, None, None);
                }
            }
            self.dc.EndDraw(None, None)
        }
    }

    fn bring_down(&self, frame: &mut Vec<u8>) -> Result<()> {
        unsafe {
            match &self.converter {
                Some(c) => {
                    let mut stream = D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: ManuallyDrop::new(Some(c.from.clone())), ..Default::default() };
                    let done = c.context.VideoProcessorBlt(&c.processor, &c.to, 0, std::slice::from_ref(&stream));
                    ManuallyDrop::drop(&mut stream.pInputSurface);
                    done?;
                    self.context.CopyResource(&self.staging, &c.result);
                }
                None => self.context.CopyResource(&self.staging, &self.mixed),
            }
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let (w, h) = (self.size.0 as usize, self.size.1 as usize);
            let (row, rows) = if self.converter.is_some() { (w, h + h / 2) } else { (w * 4, h) };
            frame.resize(self.layout().bytes(self.size), 0);
            for (y, line) in frame.chunks_exact_mut(row).enumerate().take(rows) {
                std::ptr::copy_nonoverlapping((map.pData as *const u8).add(y * map.RowPitch as usize), line.as_mut_ptr(), row);
            }
            self.context.Unmap(&self.staging, 0);
            Ok(())
        }
    }
}

/// For a recording of the screen.
pub fn frames(plan: &Plan) -> std::result::Result<Box<dyn Frames>, String> {
    let looks = Options { pointer: plan.options.pointer, clicks: plan.options.clicks };
    Ok(Box::new(Image::open(plan.area, plan.size(), looks).map_err(|e| e.message())?))
}

impl Frames for Image {
    fn layout(&self) -> Layout {
        if self.converter.is_some() { Layout::Nv12 } else { Layout::Bgra }
    }

    fn next(&mut self, frame: &mut Vec<u8>, elapsed: f32) -> std::result::Result<bool, String> {
        self.take(frame, elapsed).map_err(|e| e.message())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use velora_core::config::{Config, RecordOptions};
    use velora_core::record::encoder::{self, Engine};
    use velora_core::record::Recorder;

    #[test]
    #[ignore = "looks at the screen"]
    fn this_card_tells_colours() {
        let area = RECT { left: 0, top: 0, right: 640, bottom: 360 };
        let image = Image::open(area, (640, 360), Options { pointer: false, clicks: false }).unwrap();
        assert!(image.converter.is_some());
    }

    #[test]
    fn a_card_that_mixes_the_colours_up_is_found_out() {
        let (w, h) = (64usize, 32usize);
        let quarter = |x: usize, y: usize| video_colour(SAMPLES[(x >= w / 2) as usize + 2 * (y >= h / 2) as usize]);
        let mut frame: Vec<u8> = (0..w * h).map(|i| quarter(i % w, i / w)[0].round() as u8).collect();
        let light = frame.clone();
        frame.extend((0..w * h / 2).map(|i| quarter(i % w / 2 * 2, i / w * 2)[1 + i % 2].round() as u8));
        assert!(are_right(&frame, (64, 32)));
        // As a virtual machine does it: the light again where the colour should be.
        let wrong = [light.clone(), light[..w * h / 2].to_vec()].concat();
        assert!(!are_right(&wrong, (64, 32)) && !are_right(&[], (64, 32)));
        let red = video_colour([1.0, 0.0, 0.0]).map(f32::round);
        assert_eq!(red, [63.0, 102.0, 240.0]);
    }

    fn plan(name: &str, sound: bool) -> Plan {
        let options = RecordOptions { sound, ..Config::default().record };
        let file = std::env::temp_dir().join(format!("velora-test-{}-{name}.mp4", std::process::id()));
        Plan { area: RECT { left: 0, top: 0, right: 641, bottom: 361 }, file, options, engine: Engine::Processor }
    }

    /// Records a corner of the screen for two seconds, with a pause in the middle, and deletes it.
    #[test]
    #[ignore = "records the screen"]
    fn a_recording_is_a_video_without_its_pauses() {
        for (name, slow, sound) in [("fast", false, true), ("slow", true, false)] {
            if slow {
                unsafe { std::env::set_var("VELORA_SLOW_CAPTURE", "1") };
            }
            let plan = plan(name, sound);
            let file = plan.file.clone();
            let recorder = Recorder::start(plan, frames, || {});
            let start = Instant::now();
            while recorder.seconds() < 1.0 {
                assert!(start.elapsed() < Duration::from_secs(10), "it does not start");
                std::thread::sleep(Duration::from_millis(5));
            }
            recorder.pause(true);
            std::thread::sleep(Duration::from_millis(700));
            assert!((1.0..1.1).contains(&recorder.seconds()));
            recorder.pause(false);
            std::thread::sleep(Duration::from_millis(1000));
            let length = recorder.finish().unwrap();
            assert!((1.95..2.3).contains(&length), "{name}: {length}");
            let bytes = std::fs::read(&file).unwrap();
            assert_eq!(&bytes[4..8], b"ftyp");
            // Compressed again, it is another one and lasts the same.
            let small = file.with_extension("small.mp4");
            let how = encoder::compress(encoder::Codec::H264, Engine::Processor, 33, (640, 360), 30, false);
            let mut steps = Vec::new();
            encoder::again(&file, &small, &how, length, |at| {
                steps.push(at);
                true
            })
            .unwrap();
            assert!(steps.last().is_some_and(|s| *s > 0.9), "{steps:?}");
            assert!(std::fs::metadata(&small).unwrap().len() > 1000);
            // One that is not wanted any more leaves nothing.
            let other = file.with_extension("other.mp4");
            assert_eq!(encoder::again(&file, &other, &how, length, |_| false), Err(String::new()));
            assert!(!other.exists());
            std::fs::remove_file(file).unwrap();
            std::fs::remove_file(small).unwrap();
        }
    }
}
